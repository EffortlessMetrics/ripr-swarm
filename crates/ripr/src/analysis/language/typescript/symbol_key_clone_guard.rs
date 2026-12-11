//! RIPR-SPEC-0248 rule 5: a symbol-keyed property of a returned object is
//! invisible to an assertion that clones the result first.
//!
//! `return { host, [protocolRelative]: !protocol }` carries a property keyed
//! by a module `Symbol`. `structuredClone(parseURL(input))` copies string keys
//! only, so `expect(structuredClone(parseURL(input))).toEqual(out)` passes on
//! the edited `[protocolRelative]: protocol` just as it does on the original.
//! These readers bound the changed line, the owner's returned object and the
//! module declaration so the rule never fires on a shape it cannot read.

use super::*;

/// The identifier of a one-line computed property `[ident]: <value>,` (the
/// value balanced on the line, ended by a comma), or `None` for any other
/// shape: a literal or expression key, a method, a shorthand, a value that
/// continues on the next line, or a last property without a trailing comma.
pub(crate) fn ts_symbol_key_property(line_text: &str) -> Option<String> {
    let masked = ts_mask_literals_and_comments(line_text.trim());
    let rest = masked.strip_prefix('[')?;
    let close = rest.find(']')?;
    let key = rest[..close].trim();
    if !is_plain_identifier(key) {
        return None;
    }
    let value = rest[close + 1..].trim_start().strip_prefix(':')?.trim();
    if !value.ends_with(',') || value.starts_with(',') {
        return None;
    }
    let mut depth = 0usize;
    for ch in value.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0).then(|| key.to_string())
}

/// `true` when the module declares `ident` exactly once, at column zero, as
/// `const ident = Symbol(...)` or `Symbol.for(...)` (optionally exported), and
/// never imports, redeclares or rebinds it, nor declares `Symbol` itself.
pub(crate) fn ts_module_symbol_const(module_source: &str, ident: &str) -> bool {
    let masked = ts_mask_literals_and_comments(module_source);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let binds_name = |name: &str| {
        let mut declarations = 0usize;
        for (at, _) in masked.match_indices(name) {
            let before = &masked[..at];
            let after = &masked[at + name.len()..];
            if before.chars().next_back().is_some_and(is_word)
                || after.chars().next().is_some_and(is_word)
            {
                continue;
            }
            let keyword = before
                .trim_end()
                .rsplit(|c: char| !is_word(c))
                .next()
                .unwrap_or("");
            if matches!(
                keyword,
                "const" | "let" | "var" | "function" | "class" | "type" | "interface" | "enum"
            ) {
                declarations += 1;
            }
        }
        declarations
    };
    if binds_name("Symbol") != 0 || binds_name(ident) != 1 {
        return false;
    }
    // An import line naming the identifier can bind it too.
    let imported = masked.lines().any(|line| {
        let line = line.trim_start();
        (line.starts_with("import") || line.starts_with("export {") || line.starts_with("export *"))
            && !word_positions(line, ident).is_empty()
    });
    if imported {
        return false;
    }
    masked.lines().any(|line| {
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some(rest) = line.strip_prefix("const ") else {
            return false;
        };
        let Some((name, initializer)) = rest.split_once('=') else {
            return false;
        };
        let initializer = initializer.trim().trim_end_matches(';').trim_end();
        name.trim() == ident
            && (initializer.starts_with("Symbol(") || initializer.starts_with("Symbol.for("))
            && initializer.ends_with(')')
            && paren_balanced(initializer)
    })
}

/// `true` when, in the owner's source, `lines[changed]` is a property of an
/// object literal that the owner's own function body returns directly
/// (`return {` at the function's top level), and every mention of `ident` in
/// the owner is a computed property key `[ident]:` at a property start. A
/// read (`x[ident]`), a parameter, a local binding or an alias refuses.
pub(crate) fn ts_owner_returns_symbol_key(lines: &[String], changed: usize, ident: &str) -> bool {
    let masked = ts_mask_literals_and_comments(&lines.join("\n"));
    let masked_lines: Vec<&str> = masked.split('\n').collect();
    if masked_lines.len() != lines.len() || changed == 0 || changed >= lines.len() {
        return false;
    }
    for at in word_positions(&masked, ident) {
        let before = masked[..at].trim_end();
        let after = masked[at + ident.len()..].trim_start();
        let key_start = before
            .strip_suffix('[')
            .map(str::trim_end)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with(['{', ',']));
        let key_end = after
            .strip_prefix(']')
            .is_some_and(|rest| rest.trim_start().starts_with(':'));
        if !(key_start && key_end) {
            return false;
        }
    }
    // Unmatched openers before the changed line, outermost last.
    let prefix = masked_lines[..changed].join("\n");
    let mut depth = 0usize;
    let mut openers: Vec<(char, usize)> = Vec::new();
    for (at, ch) in prefix.char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' | '[' | '{' => openers.push((ch, at)),
            _ => {}
        }
    }
    let [(first, first_at), (second, second_at)] = openers.as_slice() else {
        return false;
    };
    let head = prefix[..*first_at].trim_end();
    let returns = head.strip_suffix("return").is_some_and(|rest| {
        !rest
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$')
    });
    *first == '{' && *second == '{' && returns && *second_at < masked_lines[0].len()
}

/// The argument of a whole `structuredClone(<argument>)` expression.
pub(crate) fn ts_structured_clone_argument(observed: &str) -> Option<&str> {
    let inner = observed
        .trim()
        .strip_prefix("structuredClone")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    paren_balanced(inner).then(|| inner.trim())
}

fn paren_balanced(text: &str) -> bool {
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// Byte offsets of word-bounded occurrences of `name` in `text`.
fn word_positions(text: &str, name: &str) -> Vec<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text.match_indices(name)
        .filter(|(at, _)| {
            !text[..*at].chars().next_back().is_some_and(is_word)
                && !text[at + name.len()..].chars().next().is_some_and(is_word)
        })
        .map(|(at, _)| at)
        .collect()
}
