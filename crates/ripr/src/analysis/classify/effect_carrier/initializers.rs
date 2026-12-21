use super::{Tok, ident, matching_close, punct};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Tokens and binding lookups share the carrier's existing per-test cache entry.
pub(super) struct TestBody {
    pub(super) source: Box<str>,
    pub(super) tokens: Box<[Tok]>,
    token_starts: Box<[usize]>,
    declarations: OnceLock<BTreeMap<String, Declarations>>,
    pub(super) handoff_observers: OnceLock<BTreeMap<usize, BTreeSet<String>>>,
}

#[derive(Default)]
struct Declarations {
    sites: Vec<BindingSite>,
    initializer: OnceLock<Option<Initializer>>,
}

#[derive(Clone)]
struct BindingSite {
    pattern_start: usize,
    depth: usize,
    mutable_binding: bool,
    tuple_element: Option<usize>,
}

#[derive(Clone, Copy)]
struct Initializer {
    annotation_start: usize,
    equals: usize,
    end: usize,
}

impl TestBody {
    pub(super) fn from_source(source: &str) -> Self {
        let (tokens, token_starts) = tokenize_with_starts(source);
        Self {
            source: source.into(),
            tokens: tokens.into_boxed_slice(),
            token_starts: token_starts.into_boxed_slice(),
            declarations: OnceLock::new(),
            handoff_observers: OnceLock::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn new(tokens: Vec<Tok>) -> Self {
        let token_starts: Vec<usize> = (0..tokens.len()).collect();
        Self {
            source: Box::<str>::default(),
            tokens: tokens.into_boxed_slice(),
            token_starts: token_starts.into_boxed_slice(),
            declarations: OnceLock::new(),
            handoff_observers: OnceLock::new(),
        }
    }

    pub(super) fn byte_offset_for_line(&self, file_start_line: usize, line: usize) -> usize {
        if self.source.is_empty() {
            return usize::MAX;
        }
        let rel = line.saturating_sub(file_start_line);
        self.source
            .split_inclusive('\n')
            .take(rel)
            .map(|row| row.len())
            .sum()
    }

    fn token_index_at_byte(&self, byte: usize) -> usize {
        if self.token_starts.is_empty() {
            return 0;
        }
        self.token_starts
            .iter()
            .position(|&start| start >= byte)
            .unwrap_or(self.tokens.len())
    }

    pub(super) fn single_let_initializer(&self, name: &str) -> Option<(&[Tok], &[Tok])> {
        self.single_let_initializer_at(name, None)
    }

    pub(super) fn single_let_initializer_at(
        &self,
        name: &str,
        visibility_byte: Option<usize>,
    ) -> Option<(&[Tok], &[Tok])> {
        let vis_token = visibility_byte
            .map(|byte| self.token_index_at_byte(byte))
            .unwrap_or(usize::MAX);
        let declarations = self
            .declarations
            .get_or_init(|| index_declarations(&self.tokens));
        let binding = declarations.get(name)?;
        let init = if visibility_byte.is_some() {
            binding.resolve(&self.tokens, vis_token, true)?
        } else {
            binding
                .initializer
                .get_or_init(|| binding.resolve(&self.tokens, vis_token, false))
                .as_ref()
                .copied()?
        };
        Some((
            &self.tokens[init.annotation_start..init.equals],
            &self.tokens[init.equals + 1..init.end],
        ))
    }
}

fn tokenize_with_starts(source: &str) -> (Vec<Tok>, Vec<usize>) {
    let mut tokens = Vec::new();
    let mut starts = Vec::new();
    let mut current = String::new();
    let mut current_start = 0usize;
    for (byte_index, ch) in source.char_indices() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if current.is_empty() {
                current_start = byte_index;
            }
            current.push(ch);
            continue;
        }
        if !current.is_empty() {
            starts.push(current_start);
            tokens.push(Tok::Ident(std::mem::take(&mut current)));
        }
        if !ch.is_whitespace() {
            starts.push(byte_index);
            tokens.push(Tok::Punct(ch));
        }
    }
    if !current.is_empty() {
        starts.push(current_start);
        tokens.push(Tok::Ident(current));
    }
    (tokens, starts)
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
        let depth = brace_depth_before(body, index);
        let mut at = index + 1;
        let pattern_mutable = ident(body, at) == Some("mut");
        if pattern_mutable {
            at += 1;
        }
        if punct(body, at, '(') {
            let Some(close) = matching_close(body, at) else {
                continue;
            };
            let pattern_start = at;
            let mut cursor = at + 1;
            let mut tuple_element = 0usize;
            while cursor < close {
                let mut mutable_binding = pattern_mutable;
                if ident(body, cursor) == Some("mut") {
                    cursor += 1;
                    mutable_binding = true;
                }
                if let Some(name) = ident(body, cursor) {
                    declarations
                        .entry(name.to_owned())
                        .or_default()
                        .sites
                        .push(BindingSite {
                            pattern_start,
                            depth,
                            mutable_binding,
                            tuple_element: Some(tuple_element),
                        });
                    tuple_element += 1;
                }
                cursor += 1;
            }
            continue;
        }
        if let Some(name) = ident(body, at) {
            declarations
                .entry(name.to_owned())
                .or_default()
                .sites
                .push(BindingSite {
                    pattern_start: at,
                    depth,
                    mutable_binding: pattern_mutable,
                    tuple_element: None,
                });
        }
    }
    declarations
}

impl Declarations {
    fn resolve(&self, body: &[Tok], vis_token: usize, scoped: bool) -> Option<Initializer> {
        let mut found = None;
        let sites: &[BindingSite] = if scoped {
            let mut ordered = self.sites.clone();
            ordered.reverse();
            // Scoped lookup prefers the latest visible `let` at the assertion.
            return ordered
                .into_iter()
                .find_map(|site| site_initializer(body, vis_token, scoped, &site));
        } else {
            &self.sites
        };
        for site in sites {
            let Some(initializer) = site_initializer(body, vis_token, scoped, site) else {
                continue;
            };
            if found.is_some() {
                return None;
            }
            found = Some(initializer);
        }
        found
    }
}

fn site_initializer(
    body: &[Tok],
    vis_token: usize,
    scoped: bool,
    site: &BindingSite,
) -> Option<Initializer> {
    if !scoped
        && site.tuple_element.is_some()
        && tuple_pattern_binding_count(body, site.pattern_start) <= 1
    {
        return None;
    }
    if site.mutable_binding {
        if !scoped {
            return None;
        }
        if binding_in_scope(body, site, vis_token) {
            return None;
        }
        return None;
    }
    if scoped && !binding_in_scope(body, site, vis_token) {
        return None;
    }
    let Some(mut initializer) = initializer_after(body, site.pattern_start) else {
        return None;
    };
    if let Some(element) = site.tuple_element {
        initializer = tuple_element_initializer(body, initializer, element)?;
    }
    Some(initializer)
}

fn tuple_pattern_binding_count(body: &[Tok], open: usize) -> usize {
    let Some(close) = matching_close(body, open) else {
        return 0;
    };
    let mut count = 0usize;
    let mut cursor = open + 1;
    while cursor < close {
        if ident(body, cursor) == Some("mut") {
            cursor += 1;
        }
        if ident(body, cursor).is_some() {
            count += 1;
        }
        cursor += 1;
    }
    count
}

fn top_level_argument_span(args: &[Tok], want: usize) -> Option<(usize, usize)> {
    let mut arg_index = 0usize;
    let mut start = 0usize;
    let mut depth = 0isize;
    for (at, token) in args.iter().enumerate() {
        match token {
            Tok::Punct('(' | '[' | '<' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '>' | '}') => depth -= 1,
            Tok::Punct(',') if depth == 0 => {
                if arg_index == want {
                    return Some((start, at));
                }
                arg_index += 1;
                start = at + 1;
            }
            _ => {}
        }
    }
    (arg_index == want).then_some((start, args.len()))
}

fn tuple_element_initializer(
    body: &[Tok],
    init: Initializer,
    element: usize,
) -> Option<Initializer> {
    let rhs_start = init.equals + 1;
    let rhs = &body[rhs_start..init.end];
    let (inner_start, inner_end) = if punct(rhs, 0, '(') && punct(rhs, rhs.len() - 1, ')') {
        (1, rhs.len().saturating_sub(1))
    } else {
        (0, rhs.len())
    };
    let inner = &rhs[inner_start..inner_end];
    let (rel_start, rel_end) = top_level_argument_span(inner, element)?;
    let elem_start = rhs_start + inner_start + rel_start;
    let elem_end = rhs_start + inner_start + rel_end;
    if elem_start >= elem_end {
        return None;
    }
    Some(Initializer {
        annotation_start: elem_start,
        equals: elem_start.saturating_sub(1),
        end: elem_end,
    })
}

fn brace_depth_before(body: &[Tok], index: usize) -> usize {
    let mut depth = 0usize;
    for token in body.iter().take(index) {
        match token {
            Tok::Punct('{') => depth += 1,
            Tok::Punct('}') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

fn binding_in_scope(body: &[Tok], site: &BindingSite, vis_token: usize) -> bool {
    if site.pattern_start >= vis_token {
        return false;
    }
    let let_depth = site.depth;
    let mut depth = let_depth;
    for token in body.iter().take(vis_token).skip(site.pattern_start) {
        match token {
            Tok::Punct('{') => depth += 1,
            Tok::Punct('}') => {
                match depth.checked_sub(1) {
                    Some(next) => depth = next,
                    None => return false,
                }
                if depth < let_depth {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn initializer_after(body: &[Tok], pattern_start: usize) -> Option<Initializer> {
    let pattern_end = if punct(body, pattern_start, '(') {
        matching_close(body, pattern_start)? + 1
    } else if ident(body, pattern_start).is_some() {
        pattern_start + 1
    } else {
        return None;
    };
    let annotation_start = pattern_end;
    let mut cursor = pattern_end;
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
