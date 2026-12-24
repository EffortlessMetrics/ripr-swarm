//! #20227: bindings the same-test pairing scan's `let name = ..` reader
//! does not see.
//!
//! `let got = over(10);` pairs the boundary call with `got`. A later
//! `let (got, _n) = (true, 1);`, `for got in [true] { .. }`,
//! `if let Some(got) = .. { .. }` or `|got| ..` binds the name again, and an
//! assertion inside that scope reads the new value, not the call's result.
//! A `match` arm and a nested `fn` bind too and are not read: an assertion
//! under either does not pair today.
//!
//! This table only hides names. The scan keeps its own bindings exactly as
//! before and asks, at the observation, which of its boundary names are
//! hidden here; a name this module does not hide reads as it did, so the
//! pairing can only be withheld, never added.
//!
//! A hidden name that is not really bound costs a discriminating test its
//! pairing, so the names come from the parsed pattern (its binding
//! identifiers, not its field names, paths or types), and a pattern that
//! does not parse hides nothing.

use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, Edition, SourceFile, ast};

/// A binding form found on one masked line, at the byte where it starts to
/// matter.
pub(super) struct Binder {
    at: usize,
    names: Vec<String>,
    scope: Scope,
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    /// In scope for the rest of the enclosing block (`let (a, b) = ..;`).
    Block,
    /// In scope inside the body that follows (`for a in .. {`,
    /// `if let Some(a) = .. {`): the next `{` outside any bracket opened
    /// after the pattern.
    Body,
    /// In scope until the expression ends: a closure's body
    /// (`|a| assert_eq!(a, true);`, `|a| { .. }`).
    Expression,
}

/// A closure body still open.
struct Expression {
    /// How many names were bound before it.
    kept: usize,
    /// Brackets it has open.
    open: u32,
    /// How many of those are the `<` of a turbofish.
    angles: u32,
}

/// Names bound again with the depth they are in scope from, in the order
/// they were bound. An entry is `true` for a binding this module read (it
/// hides) and `false` for a plain `let` the scan reads itself (it is the
/// binding in force again).
#[derive(Default)]
pub(super) struct Hidden {
    names: Vec<(String, u32, bool)>,
    expressions: Vec<Expression>,
    /// Names waiting for their body's `{`, with the brackets opened since
    /// the pattern.
    waiting: Vec<(Vec<String>, u32)>,
    /// The two characters read before this one.
    before: [char; 2],
}

impl Hidden {
    /// Read one character of a masked line at brace depth `depth`, before
    /// the scan follows its braces.
    pub(super) fn read(&mut self, binders: &[Binder], at: usize, ch: char, depth: u32) {
        // A body's brace is the first `{` outside the brackets opened since
        // its pattern: `for got in [{ true }] {` opens the body last.
        let mut still_waiting = Vec::new();
        for (names, open) in std::mem::take(&mut self.waiting) {
            match ch {
                '{' if open == 0 => {
                    for name in names {
                        self.names.push((name, depth.saturating_add(1), true));
                    }
                }
                '(' | '[' | '{' => still_waiting.push((names, open + 1)),
                ')' | ']' | '}' if open > 0 => still_waiting.push((names, open - 1)),
                // The statement or the bracket around it ended first.
                ')' | ']' | '}' => {}
                ';' if open == 0 => {}
                _ => still_waiting.push((names, open)),
            }
        }
        self.waiting = still_waiting;
        // A closure body ends at the first `,` or `;` outside its own
        // brackets, or at the bracket that closes around it. The `<` of a
        // turbofish is a bracket: `pick::<bool, u8>(got)` holds a comma.
        while let Some(body) = self.expressions.last_mut() {
            match ch {
                '<' if self.before == [':', ':'] || body.angles > 0 => {
                    body.open += 1;
                    body.angles += 1;
                    break;
                }
                '>' if body.angles > 0 && self.before[1] != '-' => {
                    body.open = body.open.saturating_sub(1);
                    body.angles -= 1;
                    break;
                }
                '(' | '[' | '{' => {
                    body.open += 1;
                    break;
                }
                ')' | ']' | '}' if body.open > 0 => {
                    body.open -= 1;
                    break;
                }
                ',' | ';' if body.open > 0 => break,
                ')' | ']' | '}' | ',' | ';' => {
                    // A `,` or `;` ends every closure body it is outside
                    // of; a bracket also closes one opened in the closure
                    // around this one, if any. Both read on.
                    let kept = body.kept;
                    self.names.truncate(kept);
                    self.expressions.pop();
                }
                _ => break,
            }
        }
        for binder in binders.iter().filter(|binder| binder.at == at) {
            match binder.scope {
                Scope::Body => {
                    self.waiting.push((binder.names.clone(), 0));
                    continue;
                }
                Scope::Expression => self.expressions.push(Expression {
                    kept: self.names.len(),
                    open: 0,
                    angles: 0,
                }),
                Scope::Block => {}
            }
            for name in &binder.names {
                self.names.push((name.clone(), depth, true));
            }
        }
        if !ch.is_whitespace() {
            self.before = [self.before[1], ch];
        }
    }

    /// A block closed: the scan is now at `depth`.
    pub(super) fn leave(&mut self, depth: u32) {
        self.names.retain(|(_, from, _)| *from <= depth);
    }

    /// A plain `let name = ..` at `depth` is the binding in force again,
    /// for as long as its block lasts.
    pub(super) fn rebound(&mut self, name: &str, depth: u32) {
        if self.names.iter().any(|(hidden, _, _)| hidden == name) {
            self.names.push((name.to_string(), depth, false));
        }
    }

    /// Whether the binding of `name` in force at `depth` is one this module
    /// read: the deepest in scope, and of those the last bound.
    pub(super) fn hides(&self, name: &str, depth: u32) -> bool {
        self.names
            .iter()
            .filter(|(hidden, from, _)| hidden == name && *from <= depth)
            .fold(
                None,
                |best: Option<(u32, bool)>, (_, from, hides)| match best {
                    Some((deepest, _)) if deepest > *from => best,
                    _ => Some((*from, *hides)),
                },
            )
            .is_some_and(|(_, hides)| hides)
    }
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The whole words of `text` with the byte each starts at.
fn words(text: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, ch) in text.char_indices() {
        match (is_word(ch), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                found.push((from, &text[from..at]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        found.push((from, &text[from..]));
    }
    found
}

/// The names `statement` binds through patterns, when it parses as the body
/// of a function without an error. Field names, paths and types are not
/// bindings; a statement that does not parse binds nothing here.
fn bound_names(statement: &str) -> Vec<String> {
    let parse = SourceFile::parse(&format!("fn f() {{ {statement} }}"), Edition::CURRENT);
    if !parse.errors().is_empty() {
        return Vec::new();
    }
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| pattern.name())
        .map(|name| name.text().to_string())
        .collect()
}

/// Where the `=` that ends a `let` pattern stands: the first `=` that is
/// not part of `==`, `=>`, `<=`, `>=`, `!=` or `..=`.
fn pattern_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    (0..bytes.len()).find(|at| {
        bytes[*at] == b'='
            && !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
            && !matches!(
                at.checked_sub(1).and_then(|before| bytes.get(before)),
                Some(b'=' | b'<' | b'>' | b'!' | b'.')
            )
    })
}

/// Whether `masked` spells anything that could bind a name: a `let`, a
/// `for`, or a closure with parameters.
pub(super) fn may_bind(masked: &str) -> bool {
    words(masked)
        .iter()
        .any(|(_, word)| matches!(*word, "let" | "for"))
        || (masked.contains('|') && !binders(masked).is_empty())
}

/// The binding forms on `masked`, one line of the test body with comments
/// and strings blanked. A `let` of one plain name is the scan's own to read
/// and is not listed, wherever it stands on the line.
pub(super) fn binders(masked: &str) -> Vec<Binder> {
    let mut found = Vec::new();
    if !(masked.contains("let") || masked.contains("for") || masked.contains('|')) {
        return found;
    }
    let all = words(masked);
    let leading = masked.len() - masked.trim_start().len();
    for (index, (at, word)) in all.iter().enumerate() {
        let after = at + word.len();
        let rest = &masked[after..];
        match *word {
            "let" => {
                if let Some(name) = super::let_binding_name(&masked[*at..]) {
                    // A plain `let` that starts its line is the scan's. One
                    // later on the line the scan does not register: it
                    // hides when its value is a literal, and is left alone
                    // otherwise (`let _a = 0; let got = over(10);` binds
                    // the boundary result again, `let got = got;` keeps it).
                    let value = rest.split(';').next().unwrap_or(rest);
                    let value = value.split_once('=').map_or("", |(_, value)| value);
                    let literal = !value.trim().is_empty()
                        && !value.contains(['(', '{', '!', '"', '\''])
                        && words(value).iter().all(|(_, word)| {
                            matches!(*word, "true" | "false")
                                || word.starts_with(|ch: char| ch.is_ascii_digit())
                        });
                    if *at != leading && literal {
                        found.push(Binder {
                            at: *at,
                            names: vec![name],
                            scope: Scope::Block,
                        });
                    }
                    continue;
                }
                let Some(end) = pattern_end(rest) else {
                    continue;
                };
                // A `let` that starts a statement, after an attribute or
                // not. `if let`, `while let` and a `let` chain bind inside
                // the body that follows them.
                let statement =
                    *at == leading || masked[..*at].trim_end().ends_with([';', '{', '}', ']']);
                let names = bound_names(&format!("let {} = ();", &rest[..end]));
                found.push(Binder {
                    at: if statement { *at } else { after + end },
                    names,
                    scope: if statement { Scope::Block } else { Scope::Body },
                });
            }
            "for" => {
                // `for<'a>` in a type and `impl X for Y` name no pattern.
                let Some(end) = all[index + 1..]
                    .iter()
                    .find(|(_, later)| *later == "in")
                    .map(|(end, _)| *end)
                else {
                    continue;
                };
                let pattern = &masked[after..end];
                if pattern.contains([';', '<']) {
                    continue;
                }
                found.push(Binder {
                    at: end,
                    names: bound_names(&format!("for {pattern} in () {{}}")),
                    scope: Scope::Body,
                });
            }
            _ => {}
        }
    }
    // Closure parameters: a `|` where an expression starts, up to the next.
    let bars: Vec<usize> = masked.match_indices('|').map(|(at, _)| at).collect();
    let mut next = 0;
    while let Some(open) = bars.get(next).copied() {
        next += 1;
        let Some(close) = bars.get(next).copied() else {
            break;
        };
        if close == open + 1 {
            // `||`: an operator, or a closure without parameters.
            next += 1;
            continue;
        }
        let before = masked[..open].trim_end();
        let starts_expression = before.is_empty()
            || before.ends_with(['=', '(', ',', '{', ';', '[', ':', '&', '>', '|'])
            || before.ends_with("move")
            || before.ends_with("return");
        if !starts_expression {
            continue;
        }
        next += 1;
        // Counted from the bar that closes the parameters, so a body that
        // starts on the next line is read, and a brace in a parameter
        // pattern is not the body's.
        found.push(Binder {
            at: close,
            names: bound_names(&format!("let _ = |{}| ();", &masked[open + 1..close])),
            scope: Scope::Expression,
        });
    }
    found.retain(|binder| !binder.names.is_empty());
    found
}
