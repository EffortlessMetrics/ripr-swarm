//! A write under one key is not seen by a read of another key (#21212).
//!
//! `cache.set("a", 2)` changed and the test checks `cache.get("b")`: both
//! versions leave `"b"` alone, so the assertion passes on both. The same holds
//! for `localStorage`, headers and attributes. Only a literal key on both
//! sides is read; any other key may be the one written.

/// Calls whose first argument is the key they write or drop.
const WRITES: [&str; 8] = [
    "set",
    "setItem",
    "setAttribute",
    "setHeader",
    "append",
    "delete",
    "removeItem",
    "removeAttribute",
];
/// Calls whose first argument is the only key they read.
const READS: [&str; 6] = [
    "get",
    "getItem",
    "getAttribute",
    "getHeader",
    "has",
    "hasAttribute",
];

/// The literal keys the changed call writes, before and after the change.
#[derive(Default)]
pub(super) struct KeyedWrite {
    keys: Vec<String>,
}

impl KeyedWrite {
    pub(super) fn read(old: Option<&str>, new: &str) -> Self {
        let mut keys = Vec::new();
        for line in old.into_iter().chain([new]) {
            match written_key(line) {
                Some(key) => keys.push(key.to_string()),
                None => return Self::default(),
            }
        }
        Self { keys }
    }

    /// Whether the change is a keyed write with literal keys.
    pub(super) fn is_read(&self) -> bool {
        !self.keys.is_empty()
    }

    /// Whether `observed` reads one literal key, and the change wrote others.
    pub(super) fn leaves_alone(&self, observed: &str) -> bool {
        self.is_read()
            && read_key(observed).is_some_and(|key| self.keys.iter().all(|written| written != key))
    }
}

/// The key of a line that is one keyed write (`cache.set("a", 1);`).
fn written_key(line: &str) -> Option<&str> {
    let call = line.trim().trim_end_matches(';').trim_end();
    let call = call.strip_prefix("await ").unwrap_or(call).trim_start();
    let (method, arguments) = member_call(call)?;
    WRITES.contains(&method).then_some(())?;
    let (key, rest) = literal(arguments)?;
    rest.trim_start().starts_with([',', ')']).then_some(key)
}

/// The key of an expression that is one keyed read (`cache.get("a")`).
fn read_key(observed: &str) -> Option<&str> {
    let call = observed.trim();
    let call = call.strip_prefix("await ").unwrap_or(call).trim_start();
    let (method, arguments) = member_call(call)?;
    READS.contains(&method).then_some(())?;
    let (key, rest) = literal(arguments)?;
    (rest.trim() == ")").then_some(key)
}

/// The method and the text behind the `(` of `a.b.method(..`: the first call of
/// the text, on a plain receiver.
fn member_call(text: &str) -> Option<(&str, &str)> {
    let (callee, arguments) = text.split_once('(')?;
    let (receiver, method) = callee.rsplit_once('.')?;
    (!receiver.is_empty()
        && receiver
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$' | '.' | '#' | '?' | '!')))
    .then_some((method, arguments))
}

/// A string literal without escapes at the start of `text`, and what follows.
fn literal(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    let quote = text.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    let (key, rest) = text.get(1..)?.split_once(quote)?;
    (!key.contains('\\')).then_some((key, rest))
}
