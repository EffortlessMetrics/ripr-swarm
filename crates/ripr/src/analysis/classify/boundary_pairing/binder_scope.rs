//! #20227: bindings the same-test pairing scan's `let name = ..` reader
//! does not see.
//!
//! `let got = over(10);` pairs the boundary call with `got`. A later
//! `let (got, _n) = (true, 1);`, `for got in [true] { .. }`,
//! `if let Some(got) = .. { .. }`, `|got| ..`, a `match` arm `Some(got) => ..`
//! or a nested `fn check(got: bool) { .. }` binds the name again, and an
//! assertion inside that scope reads the new value, not the call's result.
//!
//! This table only hides names. The scan keeps its own bindings exactly as
//! before and asks, at the observation, which of its boundary names are
//! hidden here; a name this module does not hide reads as it did, so the
//! pairing can only be withheld, never added.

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
    /// In scope inside the next block opened (`for a in ..  {`,
    /// `if let Some(a) = .. {`, `|a| {`).
    NextBlock,
    /// In scope until the expression ends: a closure or `match` arm whose
    /// body is not a block (`|a| assert_eq!(a, true);`).
    Expression,
}

/// Names bound again with the depth they are in scope from, in the order
/// they were bound, and the expression bodies still open. An entry is
/// `true` for a binding this module read (it hides) and `false` for a plain
/// `let` the scan reads itself (it is the binding in force again).
#[derive(Default)]
pub(super) struct Hidden {
    names: Vec<(String, u32, bool)>,
    /// For each open closure body that is an expression: how many names
    /// were hidden before it, and how many brackets it has open.
    expressions: Vec<(usize, u32)>,
}

impl Hidden {
    /// Read one character of a masked line at brace depth `depth`, before
    /// the scan follows its braces.
    pub(super) fn read(&mut self, binders: &[Binder], at: usize, ch: char, depth: u32) {
        for binder in binders.iter().filter(|binder| binder.at == at) {
            let from = match binder.scope {
                Scope::Block => depth,
                Scope::NextBlock => depth.saturating_add(1),
                Scope::Expression => {
                    self.expressions.push((self.names.len(), 0));
                    depth
                }
            };
            for name in &binder.names {
                self.names.push((name.clone(), from, true));
            }
        }
        // A closure body that is an expression ends at the first `,` or `;`
        // outside its own brackets, or at the bracket that closes around it.
        while let Some((kept, open)) = self.expressions.last_mut() {
            match ch {
                '(' | '[' | '{' => {
                    *open += 1;
                    break;
                }
                ')' | ']' | '}' if *open > 0 => {
                    *open -= 1;
                    break;
                }
                ',' | ';' if *open > 0 => break,
                ')' | ']' | '}' | ',' | ';' => {
                    let kept = *kept;
                    self.names.truncate(kept);
                    self.expressions.pop();
                    if matches!(ch, ',' | ';') {
                        continue;
                    }
                    // The bracket also closes one opened in the closure
                    // around this one, if any.
                }
                _ => break,
            }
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
            .fold(None, |best: Option<(u32, bool)>, (_, from, hides)| match best {
                Some((deepest, _)) if deepest > *from => best,
                _ => Some((*from, *hides)),
            })
            .is_some_and(|(_, hides)| hides)
    }
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The byte ranges of the whole words of `text`.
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

/// The names a pattern may bind: every word that can be a local's name.
/// A type or a constant spelled in the pattern is taken too, which can only
/// hide more.
fn pattern_names(pattern: &str) -> Vec<String> {
    words(pattern)
        .into_iter()
        .map(|(_, word)| word)
        .filter(|word| {
            !matches!(*word, "mut" | "ref" | "_" | "box" | "in" | "let")
                && !word.starts_with(|ch: char| ch.is_ascii_digit())
        })
        .map(str::to_string)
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

/// The binding forms on `masked`, one line of the test body with comments
/// and strings blanked. `plain_let` says the line's leading `let` binds one
/// plain name, which the scan reads itself.
pub(super) fn binders(masked: &str, plain_let: bool) -> Vec<Binder> {
    let mut found = Vec::new();
    if !(masked.contains("let")
        || masked.contains("for")
        || masked.contains("fn")
        || masked.contains("=>")
        || masked.contains('|'))
    {
        return found;
    }
    let all = words(masked);
    let leading = masked.len() - masked.trim_start().len();
    for (index, (at, word)) in all.iter().enumerate() {
        let rest = &masked[at + word.len()..];
        match *word {
            "let" => {
                let statement = *at == leading
                    || masked[..*at]
                        .trim_end()
                        .ends_with(|ch: char| matches!(ch, ';' | '{' | '}'));
                if statement && *at == leading && plain_let {
                    continue;
                }
                let Some(end) = pattern_end(rest) else {
                    continue;
                };
                found.push(Binder {
                    at: *at,
                    names: pattern_names(&rest[..end]),
                    // `if let`, `while let` and a `let` chain bind inside
                    // the block that follows them.
                    scope: if statement {
                        Scope::Block
                    } else {
                        Scope::NextBlock
                    },
                });
            }
            "for" => {
                // `for<'a>` in a type and `impl X for Y` name no pattern.
                let Some((_, pattern)) = all[index + 1..]
                    .iter()
                    .find(|(_, later)| *later == "in")
                    .map(|(end, _)| (end, &masked[at + word.len()..*end]))
                else {
                    continue;
                };
                if pattern.contains(['{', ';', '<']) {
                    continue;
                }
                found.push(Binder {
                    at: *at,
                    names: pattern_names(pattern),
                    scope: Scope::NextBlock,
                });
            }
            "fn" => {
                // A nested function's parameters, and whatever else its
                // signature spells, inside its body.
                let signature = rest.split('{').next().unwrap_or(rest);
                found.push(Binder {
                    at: *at,
                    names: pattern_names(signature),
                    scope: Scope::NextBlock,
                });
            }
            _ => {}
        }
    }
    // A `match` arm: its pattern is what stands before `=>`, after the
    // brace that opens the `match` when that is on the line and before the
    // arm's `if` guard.
    if let Some(arrow) = masked.find("=>") {
        let block = masked[arrow + 2..].trim_start().starts_with('{');
        let head = &masked[..arrow];
        let head = head.rfind('{').map_or(head, |open| &head[open + 1..]);
        let pattern = words(head)
            .into_iter()
            .find(|(_, word)| *word == "if")
            .map_or(head, |(guard, _)| &head[..guard]);
        found.push(Binder {
            at: if block { arrow } else { arrow + 1 },
            names: pattern_names(pattern),
            scope: if block {
                Scope::NextBlock
            } else {
                Scope::Expression
            },
        });
    }
    // Closure parameters: a `|` where an expression starts, up to the next.
    let mut bars = masked.match_indices('|').map(|(at, _)| at).peekable();
    while let Some(open) = bars.next() {
        let before = masked[..open].trim_end();
        let starts_expression = before.is_empty()
            || before.ends_with(|ch: char| matches!(ch, '=' | '(' | ',' | '{' | ';' | '[' | ':'))
            || before.ends_with("move")
            || before.ends_with("return");
        if !starts_expression {
            continue;
        }
        let Some(close) = bars.next() else {
            break;
        };
        if close == open + 1 {
            continue;
        }
        let after = &masked[close + 1..];
        let body = after.trim_start();
        let block = body.starts_with('{') || body.starts_with("->");
        found.push(Binder {
            // An expression body is counted from the bar that closes the
            // parameters, so a body that starts on the next line is read.
            at: if block { open } else { close },
            names: pattern_names(&masked[open + 1..close]),
            scope: if block {
                Scope::NextBlock
            } else {
                Scope::Expression
            },
        });
    }
    found
}
