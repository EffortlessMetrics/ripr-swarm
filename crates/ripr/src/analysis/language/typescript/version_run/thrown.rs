//! What `toThrow(..)` asks of the error that a callback throws (#21437).

use super::*;

/// The built-in classes whose first argument is the message.
const ERRORS: [&str; 7] = [
    "Error",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
];

/// What stands for the argument of `.not.toThrow()`: no code reads so.
pub(in super::super) const NO_THROW: &str = "!";

enum Asks<'t> {
    AnyError,
    Nothing,
    Class(&'t str),
    /// A part of the message, as written: `"too big"`.
    Message(&'t str),
    /// `/too big/`.
    Pattern(&'t str),
}

impl<'t> Asks<'t> {
    fn read(written: &'t str) -> Option<Self> {
        let written = written.trim();
        let inside = |quote: char| {
            let text = written.strip_prefix(quote)?.strip_suffix(quote)?;
            (!text.contains([quote, '\\', '\n'])).then_some(text)
        };
        if written.is_empty() {
            return Some(Self::AnyError);
        }
        if written == NO_THROW {
            return Some(Self::Nothing);
        }
        if let Some(class) = ERRORS.iter().find(|class| **class == written) {
            return Some(Self::Class(class));
        }
        if let Some(text) = inside('"').or_else(|| inside('\'')) {
            return Some(Self::Message(text));
        }
        inside('/').map(|_| Self::Pattern(written))
    }
}

/// For each row the assertion runs under, whether its callback throws what is
/// asked for. `None` when that is not sure.
pub(super) fn meets<'a>(
    test: &test_scope::TestFile<'a>,
    observed: &Observed,
    version: &mut Version<'a>,
    allocator: &'a Allocator,
) -> Option<Vec<bool>> {
    let asks = Asks::read(observed.computed.as_deref()?)?;
    let rows = test.values(observed, version, allocator)?;
    let mut met = Vec::with_capacity(rows.len());
    for row in rows {
        met.push(match &row {
            Value::Undefined => matches!(asks, Asks::Nothing),
            Value::Thrown(thrown) if !version.run.rejects => {
                let (class, given) = &**thrown;
                match asks {
                    Asks::AnyError => true,
                    Asks::Nothing => false,
                    // An error class of the project may set another message.
                    _ if !is_built_in(class, version, test) => return None,
                    Asks::Class(asked) => asked == "Error" || asked == class,
                    Asks::Message(part) => message(given)?.contains(part),
                    Asks::Pattern(pattern) => {
                        let text = serde_json::to_string(message(given)?).ok()?;
                        let matches = Observed {
                            text: format!("({pattern}).test({text})"),
                            start: observed.start,
                            by_content: false,
                            expected: None,
                            computed: None,
                            throws: false,
                            equality: None,
                        };
                        match test.values(&matches, version, allocator)?.as_slice() {
                            [Value::Bool(matches)] => *matches,
                            _ => return None,
                        }
                    }
                }
            }
            _ => return None,
        });
    }
    Some(met)
}

fn message<'v>(given: &'v [Value<'_>]) -> Option<&'v str> {
    match given {
        [] => Some(""),
        [Value::Str(text), ..] => Some(text),
        _ => None,
    }
}

/// Whether `class` is the language's own in every file the run read.
fn is_built_in(class: &str, version: &Version<'_>, test: &test_scope::TestFile<'_>) -> bool {
    let imported = version.imported.iter().map(|(_, facts)| facts);
    ERRORS.contains(&class)
        && imported
            .chain([&version.facts, test.facts()])
            .all(|facts| facts.leaves(class))
}
