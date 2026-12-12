use super::{Tok, ident, punct};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Tokens and binding lookups share the carrier's existing per-test cache entry.
pub(super) struct TestBody {
    pub(super) tokens: Box<[Tok]>,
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
    pub(super) fn new(tokens: Vec<Tok>) -> Self {
        Self {
            tokens: tokens.into_boxed_slice(),
            declarations: OnceLock::new(),
            handoff_observers: OnceLock::new(),
        }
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
