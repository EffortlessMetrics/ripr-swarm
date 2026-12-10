//! #18868: the owner's other throw and reject sites, read so that a pinned
//! error message credits a message change only when no other site of the
//! owner can throw that same message.
//!
//! `assert.throws(() => parse(''), { message: 'invalid media type' })` pins
//! the old message of an edited `throw`. When another, unchanged `throw` in
//! `parse` throws the same message, the test can pass on both versions by
//! reaching that other site instead of the edited one.

use super::*;

/// The source text of every `throw` statement and `reject` call in the
/// owner except one changed site: the first statement that holds a line
/// equal to `changed_line`. `None` when the owner source is unread or ripr
/// cannot map its masked text back to the source.
pub(super) fn other_throw_sites(owner_source: &str, changed_line: &str) -> Option<Vec<String>> {
    let masked = ts_mask_literals_and_comments(owner_source);
    if masked.len() != owner_source.len() {
        return None;
    }
    let changed = changed_line.trim();
    let mut skipped_changed = false;
    let mut sites = Vec::new();
    for start in keyword_starts(&masked, "throw")
        .into_iter()
        .chain(keyword_starts(&masked, "reject"))
    {
        let end = statement_end(&masked, start);
        let text = owner_source.get(start..end)?;
        // A statement holds the changed line when one of the source lines
        // it touches is that line.
        let line_start = owner_source[..start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = owner_source[end..]
            .find('\n')
            .map_or(owner_source.len(), |at| end + at);
        let holds_changed = owner_source[line_start..line_end]
            .lines()
            .any(|line| line.trim() == changed);
        if holds_changed && !skipped_changed {
            skipped_changed = true;
            continue;
        }
        sites.push(text.to_string());
    }
    Some(sites)
}

/// Whether a thrown or rejected site may carry `message`: it holds that
/// literal, a template or `+` concatenation that might build it, or no
/// literal at all (a forwarded error or a message read from a variable),
/// so ripr cannot tell what it throws.
pub(super) fn site_may_carry(site: &str, message: &str) -> bool {
    let Some(tokens) = tokenize(site) else {
        return true;
    };
    let mut any_literal = false;
    let concatenates = tokens
        .iter()
        .any(|token| matches!(token, LineToken::Other(op) if op == "+"));
    for token in &tokens {
        match token {
            LineToken::Literal(value) => {
                any_literal = true;
                if value == message || (concatenates && message.contains(value.as_str())) {
                    return true;
                }
            }
            LineToken::Template { .. } => return true,
            LineToken::Other(_) => {}
        }
    }
    !any_literal
}

/// Byte offsets where `word` starts as a whole word in masked code.
fn keyword_starts(masked: &str, word: &str) -> Vec<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    masked
        .match_indices(word)
        .filter(|(at, _)| {
            let before = masked[..*at].chars().next_back();
            let after = masked[at + word.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .map(|(at, _)| at)
        .collect()
}

/// The end of the statement starting at `start`: a `;` or line break at
/// bracket depth 0, or a closing bracket that leaves the enclosing block.
fn statement_end(masked: &str, start: usize) -> usize {
    let mut depth = 0usize;
    for (offset, ch) in masked[start..].char_indices() {
        let at = start + offset;
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    return at;
                }
                depth -= 1;
                if depth == 0 && masked[start..at].trim_start().starts_with("reject") {
                    return at + 1;
                }
            }
            ';' | '\n' if depth == 0 => return at,
            _ => {}
        }
    }
    masked.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "function parse (header) {\n  if (header.length === 0) {\n    throw new TypeError('invalid media type')\n  }\n  if (!header.includes('/')) {\n    throw new TypeError('invalid media-type')\n  }\n  return header\n}";

    #[test]
    fn the_changed_throw_is_left_out_and_the_other_kept() {
        let sites = other_throw_sites(OWNER, "throw new TypeError('invalid media-type')");
        assert_eq!(
            sites,
            Some(vec![
                "throw new TypeError('invalid media type')".to_string()
            ])
        );
    }

    #[test]
    fn a_multi_line_throw_keeps_its_message_argument() {
        let owner = "function f (a) {\n  if (a) throw new TypeError(\n    'bad'\n  );\n  throw new Error('x');\n}";
        let sites = other_throw_sites(owner, "throw new Error('y');");
        let sites = sites.unwrap_or_default();
        assert!(sites.iter().any(|site| site_may_carry(site, "bad")));
        assert!(!sites.iter().any(|site| site_may_carry(site, "y")));
    }

    #[test]
    fn a_second_identical_changed_line_counts_as_another_site() {
        let owner = "function f (a) {\n  if (a) {\n    throw new Error('x')\n  }\n  throw new Error('x')\n}";
        let sites = other_throw_sites(owner, "throw new Error('x')").unwrap_or_default();
        assert_eq!(sites.len(), 1);
    }

    #[test]
    fn words_in_strings_and_comments_are_not_sites() {
        let owner = "function f () {\n  // throw new Error('x')\n  const s = 'throw reject'\n  throw new Error('y')\n}";
        assert_eq!(
            other_throw_sites(owner, "throw new Error('y')"),
            Some(Vec::new())
        );
    }

    #[test]
    fn a_reject_call_is_a_site() {
        let owner = "function f () {\n  return new Promise((resolve, reject) => { reject(new Error('x')); throw new Error('y') })\n}";
        let sites = other_throw_sites(owner, "nothing").unwrap_or_default();
        assert!(sites.iter().any(|site| site == "reject(new Error('x'))"));
    }

    #[test]
    fn unreadable_or_built_messages_may_carry_any_message() {
        assert!(site_may_carry("throw err", "x"));
        assert!(site_may_carry("throw new Error(msg)", "x"));
        assert!(site_may_carry("throw new Error(`bad ${a}`)", "bad 1"));
        assert!(site_may_carry("throw new Error('bad ' + a)", "bad 1"));
        assert!(!site_may_carry("throw new Error('bad ' + a)", "worse"));
        assert!(site_may_carry("throw new Error('x')", "x"));
        assert!(!site_may_carry("throw new Error('y')", "x"));
    }
}
