//! A small regular-expression matcher for the literals the version
//! evaluator reads (`/~/g`, `/[^a-z0-9]+/g`, `/^\s+|\s+$/g`).
//!
//! It follows JavaScript's backtracking order over ASCII text. Lookaround,
//! back-references, named groups and any flag besides `g` and `i` are not
//! read: [`Pattern::parse`] gives `None` and the caller keeps its verdict.

use super::budget;

/// Work allowed for one search; a pattern that needs more is not read.
const STEP_LIMIT: usize = 20_000;

#[derive(Clone, Debug, PartialEq)]
enum Node {
    /// One byte the set accepts.
    Set(Set),
    Start,
    End,
    /// `\b`, or `\B` when `false`.
    WordEdge(bool),
    Group(Vec<Vec<Node>>),
    Repeat {
        node: Box<Node>,
        least: usize,
        most: usize,
        greedy: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Set {
    negated: bool,
    ranges: Vec<(u8, u8)>,
}

impl Set {
    fn one(byte: u8) -> Self {
        Self {
            negated: false,
            ranges: vec![(byte, byte)],
        }
    }

    /// The same set in as few ranges as it takes, so a class that lists a
    /// character a thousand times costs no more than one that lists it once.
    fn merged(mut self) -> Self {
        self.ranges.sort_unstable();
        let mut merged: Vec<(u8, u8)> = Vec::new();
        for (from, to) in self.ranges {
            match merged.last_mut() {
                Some((_, end)) if from <= end.saturating_add(1) => *end = (*end).max(to),
                _ => merged.push((from, to)),
            }
        }
        Self {
            negated: self.negated,
            ranges: merged,
        }
    }

    fn accepts(&self, byte: u8, fold: bool) -> bool {
        let holds = |byte: u8| {
            self.ranges
                .iter()
                .any(|(from, to)| (*from..=*to).contains(&byte))
        };
        let held = holds(byte)
            || (fold && (holds(byte.to_ascii_lowercase()) || holds(byte.to_ascii_uppercase())));
        held != self.negated
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pattern {
    alternatives: Vec<Vec<Node>>,
    pub(super) global: bool,
    /// Whether a group captures: `split` and a replacer see its text.
    pub(super) captures: bool,
    fold: bool,
}

impl Pattern {
    pub(super) fn parse(source: &str, flags: &str) -> Option<Self> {
        if !source.is_ascii() || !flags.chars().all(|flag| matches!(flag, 'g' | 'i')) {
            return None;
        }
        let mut reader = Reader {
            bytes: source.as_bytes(),
            at: 0,
            captures: false,
        };
        let alternatives = reader.alternatives(0)?;
        (reader.at == source.len()).then(|| Self {
            alternatives,
            global: flags.contains('g'),
            captures: reader.captures,
            fold: flags.contains('i'),
        })
    }

    /// The first match at or after `from`. The outer `None` is a search that
    /// needs more work than allowed.
    pub(super) fn find(&self, text: &str, from: usize) -> Option<Option<(usize, usize)>> {
        let mut run = Run {
            text: text.as_bytes(),
            fold: self.fold,
            steps: 0,
        };
        for start in from..=text.len() {
            let before = run.steps;
            let end = run.any(&self.alternatives, start, &mut |_, end| Some(end));
            budget::spend(run.steps - before + 1)?;
            if run.steps > STEP_LIMIT {
                return None;
            }
            if let Some(end) = end {
                return Some(Some((start, end)));
            }
        }
        Some(None)
    }

    /// Every match a global search visits, or the first one.
    pub(super) fn matches(&self, text: &str, all: bool) -> Option<Vec<(usize, usize)>> {
        let mut found = Vec::new();
        let mut from = 0;
        while from <= text.len()
            && let Some((start, end)) = self.find(text, from)?
        {
            found.push((start, end));
            if !all {
                break;
            }
            from = if end == start { end + 1 } else { end };
        }
        Some(found)
    }
}

struct Reader<'s> {
    bytes: &'s [u8],
    at: usize,
    captures: bool,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn take(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    fn alternatives(&mut self, depth: usize) -> Option<Vec<Vec<Node>>> {
        if depth > 16 {
            return None;
        }
        let mut alternatives = vec![Vec::new()];
        while let Some(byte) = self.peek() {
            match byte {
                b'|' => {
                    self.at += 1;
                    alternatives.push(Vec::new());
                }
                b')' => break,
                _ => {
                    let node = self.atom(depth)?;
                    let node = self.repeated(node)?;
                    alternatives.last_mut()?.push(node);
                }
            }
        }
        Some(alternatives)
    }

    fn atom(&mut self, depth: usize) -> Option<Node> {
        match self.take()? {
            b'^' => Some(Node::Start),
            b'$' => Some(Node::End),
            b'.' => Some(Node::Set(Set {
                negated: true,
                ranges: vec![(b'\n', b'\n'), (b'\r', b'\r')],
            })),
            b'(' => {
                if self.peek() == Some(b'?') {
                    self.at += 1;
                    if self.take()? != b':' {
                        return None;
                    }
                } else {
                    self.captures = true;
                }
                let alternatives = self.alternatives(depth + 1)?;
                (self.take()? == b')').then_some(Node::Group(alternatives))
            }
            b'[' => self.class(),
            b'\\' => match self.take()? {
                b'b' => Some(Node::WordEdge(true)),
                b'B' => Some(Node::WordEdge(false)),
                escaped => Some(Node::Set(escaped_set(escaped)?)),
            },
            b'*' | b'+' | b'?' | b'{' | b'}' | b']' => None,
            byte => Some(Node::Set(Set::one(byte))),
        }
    }

    fn class(&mut self) -> Option<Node> {
        let mut set = Set::default();
        if self.peek() == Some(b'^') {
            self.at += 1;
            set.negated = true;
        }
        loop {
            let low = match self.take()? {
                b']' => return Some(Node::Set(set.merged())),
                b'\\' => {
                    let escaped = self.take()?;
                    let escaped = if escaped == b'b' {
                        Set::one(8)
                    } else {
                        escaped_set(escaped)?
                    };
                    match (escaped.negated, escaped.ranges.as_slice()) {
                        (false, [(low, high)]) if low == high => *low,
                        (false, ranges) => {
                            set.ranges.extend_from_slice(ranges);
                            continue;
                        }
                        (true, _) => return None,
                    }
                }
                byte => byte,
            };
            if self.peek() == Some(b'-') && self.bytes.get(self.at + 1) != Some(&b']') {
                self.at += 1;
                let high = match self.take()? {
                    b'\\' => match escaped_set(self.take()?)?.ranges.as_slice() {
                        [(low, high)] if low == high => *low,
                        _ => return None,
                    },
                    byte => byte,
                };
                if high < low {
                    return None;
                }
                set.ranges.push((low, high));
            } else {
                set.ranges.push((low, low));
            }
        }
    }

    fn repeated(&mut self, node: Node) -> Option<Node> {
        let (least, most) = match self.peek() {
            Some(b'*') => (0, usize::MAX),
            Some(b'+') => (1, usize::MAX),
            Some(b'?') => (0, 1),
            Some(b'{') => {
                self.at += 1;
                let least = self.number()?;
                let most = match self.peek()? {
                    b',' => {
                        self.at += 1;
                        if self.peek()? == b'}' {
                            usize::MAX
                        } else {
                            self.number()?
                        }
                    }
                    _ => least,
                };
                if self.peek()? != b'}' || most < least {
                    return None;
                }
                (least, most)
            }
            _ => return Some(node),
        };
        self.at += 1;
        let greedy = self.peek() != Some(b'?');
        if !greedy {
            self.at += 1;
        }
        Some(Node::Repeat {
            node: Box::new(node),
            least,
            most,
            greedy,
        })
    }

    fn number(&mut self) -> Option<usize> {
        let start = self.at;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.at += 1;
        }
        std::str::from_utf8(self.bytes.get(start..self.at)?)
            .ok()?
            .parse()
            .ok()
            .filter(|number| *number <= 1000)
    }
}

/// The bytes an escape accepts; `None` for a reference or an unknown letter.
fn escaped_set(escaped: u8) -> Option<Set> {
    let set = |negated: bool, ranges: &[(u8, u8)]| {
        Some(Set {
            negated,
            ranges: ranges.to_vec(),
        })
    };
    const WORD: [(u8, u8); 4] = [(b'a', b'z'), (b'A', b'Z'), (b'0', b'9'), (b'_', b'_')];
    const SPACE: [(u8, u8); 2] = [(9, 13), (b' ', b' ')];
    match escaped {
        b'd' => set(false, &[(b'0', b'9')]),
        b'D' => set(true, &[(b'0', b'9')]),
        b'w' => set(false, &WORD),
        b'W' => set(true, &WORD),
        b's' => set(false, &SPACE),
        b'S' => set(true, &SPACE),
        b'n' => Some(Set::one(b'\n')),
        b'r' => Some(Set::one(b'\r')),
        b't' => Some(Set::one(b'\t')),
        byte if byte.is_ascii_alphanumeric() => None,
        byte => Some(Set::one(byte)),
    }
}

struct Run<'t> {
    text: &'t [u8],
    fold: bool,
    steps: usize,
}

/// What follows a node; it receives the position the node ended at.
type Next<'n> = &'n mut dyn FnMut(&mut Run<'_>, usize) -> Option<usize>;

impl Run<'_> {
    fn any(&mut self, alternatives: &[Vec<Node>], at: usize, next: Next<'_>) -> Option<usize> {
        alternatives
            .iter()
            .find_map(|nodes| self.sequence(nodes, at, next))
    }

    fn sequence(&mut self, nodes: &[Node], at: usize, next: Next<'_>) -> Option<usize> {
        self.steps += 1;
        if self.steps > STEP_LIMIT {
            return None;
        }
        let Some((first, rest)) = nodes.split_first() else {
            return next(self, at);
        };
        self.node(first, at, &mut |run, at| run.sequence(rest, at, next))
    }

    fn node(&mut self, node: &Node, at: usize, next: Next<'_>) -> Option<usize> {
        self.steps += 1;
        if self.steps > STEP_LIMIT {
            return None;
        }
        match node {
            Node::Set(set) => {
                let byte = *self.text.get(at)?;
                if set.accepts(byte, self.fold) {
                    next(self, at + 1)
                } else {
                    None
                }
            }
            Node::Start => (at == 0).then(|| next(self, at)).flatten(),
            Node::End => (at == self.text.len()).then(|| next(self, at)).flatten(),
            Node::WordEdge(wanted) => {
                let word = |at: Option<usize>| {
                    at.and_then(|at| self.text.get(at))
                        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                };
                let edge = word(at.checked_sub(1)) != word(Some(at));
                (edge == *wanted).then(|| next(self, at)).flatten()
            }
            Node::Group(alternatives) => self.any(alternatives, at, next),
            Node::Repeat {
                node,
                least,
                most,
                greedy,
            } => self.repeat(node, *least, *most, *greedy, at, next),
        }
    }

    fn repeat(
        &mut self,
        node: &Node,
        least: usize,
        most: usize,
        greedy: bool,
        at: usize,
        next: Next<'_>,
    ) -> Option<usize> {
        self.steps += 1;
        if self.steps > STEP_LIMIT {
            return None;
        }
        if least == 0
            && !greedy
            && let Some(end) = next(self, at)
        {
            return Some(end);
        }
        if most > 0 {
            let more = most.saturating_sub(usize::from(most != usize::MAX));
            let taken = self.node(node, at, &mut |run, end| {
                // An empty round ends the loop, as JavaScript does.
                if end == at && least == 0 {
                    return None;
                }
                run.repeat(node, least.saturating_sub(1), more, greedy, end, next)
            });
            if taken.is_some() {
                return taken;
            }
        }
        if least == 0 && greedy {
            return next(self, at);
        }
        None
    }
}
