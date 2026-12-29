use super::{Tok, ident, matching_close, punct, tokenize_with_lines, top_level_elements};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::OnceLock;

/// Tokens and binding lookups share the carrier's existing per-test cache entry.
pub(super) struct TestBody {
    pub(super) tokens: Box<[Tok]>,
    /// The body line of each token.
    lines: Box<[usize]>,
    lets: OnceLock<Vec<ScopedLet>>,
    declarations: OnceLock<BTreeMap<String, Declarations>>,
    pub(super) handoff_observers: OnceLock<BTreeMap<usize, BTreeSet<String>>>,
}

#[derive(Default)]
struct Declarations {
    names_at: Vec<usize>,
    initializer: OnceLock<Option<Initializer>>,
}

struct Initializer {
    annotation_start: usize,
    equals: usize,
    end: usize,
}

impl TestBody {
    pub(super) fn from_source(source: &str) -> Self {
        let (tokens, lines) = tokenize_with_lines(source);
        Self {
            tokens: tokens.into_boxed_slice(),
            lines: lines.into_boxed_slice(),
            lets: OnceLock::new(),
            declarations: OnceLock::new(),
            handoff_observers: OnceLock::new(),
        }
    }

    /// The token where `text` starts on body line `line`, or that line's
    /// first token when it is not spelled there.
    pub(super) fn position_of(&self, line: usize, text: &[Tok]) -> usize {
        let start = self.lines.partition_point(|at| *at < line);
        let end = self.lines.partition_point(|at| *at <= line);
        let text = text.strip_suffix(&[Tok::Punct(';')]).unwrap_or(text);
        (start..end)
            .find(|at| self.tokens[*at..].starts_with(text))
            .unwrap_or(start)
    }

    /// What `name` is bound to at token `at`: the last `let` before it whose
    /// block is still open.
    pub(super) fn visible_let(&self, name: &str, at: usize) -> VisibleLet<'_> {
        let lets = self.lets.get_or_init(|| scoped_lets(&self.tokens));
        let Some(bound) = lets.iter().rev().find(|bound| {
            bound.scope.contains(&at)
                && self.tokens[bound.pattern.clone()]
                    .iter()
                    .any(|token| matches!(token, Tok::Ident(word) if word == name))
        }) else {
            return VisibleLet::Unbound;
        };
        bound.value_of(&self.tokens, name).map_or(
            VisibleLet::Opaque,
            |(annotation, initializer)| VisibleLet::Bound {
                annotation,
                initializer,
                at: bound.pattern.start,
            },
        )
    }

    pub(super) fn single_let_initializer(&self, name: &str) -> Option<(&[Tok], &[Tok])> {
        let declarations = self
            .declarations
            .get_or_init(|| index_declarations(&self.tokens));
        let binding = declarations.get(name)?;
        let init = binding
            .initializer
            .get_or_init(|| binding.resolve(&self.tokens))
            .as_ref()?;
        Some((
            &self.tokens[init.annotation_start..init.equals],
            &self.tokens[init.equals + 1..init.end],
        ))
    }
}

/// The binding a name reads at one place of a test body.
#[derive(Debug, PartialEq)]
pub(super) enum VisibleLet<'a> {
    /// No `let` in scope binds the name.
    Unbound,
    /// The `let` in scope is mutable, uninitialized, or destructures a value
    /// whose parts the tokens do not name.
    Opaque,
    Bound {
        annotation: &'a [Tok],
        initializer: &'a [Tok],
        /// Where the initializer's own names are read.
        at: usize,
    },
}

/// A `let` statement and the tokens it is in scope for: from its end to the
/// close of its block.
struct ScopedLet {
    pattern: Range<usize>,
    initializer: Option<Initializer>,
    scope: Range<usize>,
}

impl ScopedLet {
    fn value_of<'a>(&self, body: &'a [Tok], name: &str) -> Option<(&'a [Tok], &'a [Tok])> {
        let init = self.initializer.as_ref()?;
        let annotation = &body[init.annotation_start..init.equals];
        let value = &body[init.equals + 1..init.end];
        let pattern = &body[self.pattern.clone()];
        if let [Tok::Ident(_)] = pattern {
            return Some((annotation, value));
        }
        // `let (h, n) = (a, b);`: the parts line up when both are plain tuples
        // of one length.
        let names = tuple_elements(pattern)?;
        let values = tuple_elements(value)?;
        if names.len() != values.len() || pattern.contains(&Tok::Punct('.')) {
            return None;
        }
        let element = names
            .iter()
            .position(|element| matches!(element, [Tok::Ident(word)] if word == name))?;
        Some((annotation, values[element]))
    }
}

fn tuple_elements(tokens: &[Tok]) -> Option<Vec<&[Tok]>> {
    (punct(tokens, 0, '(') && matching_close(tokens, 0) == Some(tokens.len() - 1))
        .then(|| top_level_elements(&tokens[1..tokens.len() - 1]))
}

fn scoped_lets(body: &[Tok]) -> Vec<ScopedLet> {
    let mut lets: Vec<ScopedLet> = Vec::new();
    // The lets of each open block, innermost last.
    let mut blocks: Vec<Vec<usize>> = vec![Vec::new()];
    for (index, token) in body.iter().enumerate() {
        match token {
            Tok::Punct('{') => blocks.push(Vec::new()),
            Tok::Punct('}') => {
                for bound in blocks.pop().unwrap_or_default() {
                    lets[bound].scope.end = index;
                }
            }
            Tok::Ident(word) if word == "let" => {
                // An `if let` or `while let` binds only in its own block.
                let condition = index > 0
                    && (punct(body, index - 1, '&')
                        || matches!(ident(body, index - 1), Some("if" | "while")));
                if condition {
                    continue;
                }
                let pattern = index + 1..pattern_end(body, index + 1);
                let initializer = initializer_after(body, pattern.end - 1);
                let end = initializer.as_ref().map_or(pattern.end, |init| init.end);
                if let Some(block) = blocks.last_mut() {
                    block.push(lets.len());
                }
                lets.push(ScopedLet {
                    pattern,
                    initializer,
                    scope: end..body.len(),
                });
            }
            _ => {}
        }
    }
    lets
}

/// The end of the pattern starting at `start`: its type annotation, `=` or `;`.
fn pattern_end(body: &[Tok], start: usize) -> usize {
    let mut depth = 0isize;
    let mut at = start;
    while let Some(token) = body.get(at) {
        match token {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => depth -= 1,
            Tok::Punct('=' | ';') if depth <= 0 => break,
            // A path separator (`Foo::Bar`) stays in the pattern.
            Tok::Punct(':')
                if depth <= 0 && !punct(body, at + 1, ':') && !punct(body, at - 1, ':') =>
            {
                break;
            }
            _ => {}
        }
        if depth < 0 {
            break;
        }
        at += 1;
    }
    at
}

/// Collect only declaration heads. Nested blocks also count for shadowing, and
/// annotations and values need examining only for names an assertion reaches.
fn index_declarations(body: &[Tok]) -> BTreeMap<String, Declarations> {
    #[cfg(test)]
    super::INITIALIZER_INDEX_COUNT.with(|count| count.set(count.get() + 1));
    let mut declarations = BTreeMap::<String, Declarations>::new();
    for (index, token) in body.iter().enumerate() {
        if !matches!(token, Tok::Ident(word) if word == "let") {
            continue;
        }
        let mut at = index + 1;
        if ident(body, at) == Some("mut") {
            at += 1;
        }
        if let Some(name) = ident(body, at) {
            declarations
                .entry(name.to_owned())
                .or_default()
                .names_at
                .push(at);
        }
    }
    declarations
}

impl Declarations {
    fn resolve(&self, body: &[Tok]) -> Option<Initializer> {
        let mut found = None;
        for &at in &self.names_at {
            // Later writes to a mutable binding are not tracked, even if the
            // declaration itself has no initializer.
            if ident(body, at - 1) == Some("mut") {
                return None;
            }
            if let Some(initializer) = initializer_after(body, at) {
                if found.is_some() {
                    return None;
                }
                found = Some(initializer);
            }
        }
        found
    }
}

fn initializer_after(body: &[Tok], name_at: usize) -> Option<Initializer> {
    let annotation_start = name_at + 1;
    let mut cursor = annotation_start;
    let mut depth = 0isize;
    while let Some(token) = body.get(cursor) {
        match token {
            Tok::Punct('<' | '(' | '[') => depth += 1,
            Tok::Punct('>' | ')' | ']') => depth -= 1,
            Tok::Punct('=') if depth <= 0 => break,
            Tok::Punct(';') => break,
            _ => {}
        }
        cursor += 1;
    }
    if !punct(body, cursor, '=') {
        return None;
    }
    let mut end = cursor + 1;
    let mut depth = 0isize;
    while let Some(token) = body.get(end) {
        match token {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => depth -= 1,
            Tok::Punct(';') if depth <= 0 => break,
            _ => {}
        }
        if depth < 0 {
            break;
        }
        end += 1;
    }
    Some(Initializer {
        annotation_start,
        equals: cursor,
        end,
    })
}
