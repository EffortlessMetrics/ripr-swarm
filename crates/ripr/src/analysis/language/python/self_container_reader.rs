//! Reader evidence for a private container a method records into (#16010).
//!
//! `self._seen.append(n + 1)` in an ordinary method changes what the object
//! holds, not what the method returns. A test that calls the method and pins
//! its return value reaches the owner without observing the recorded value,
//! so a strong oracle on that result must not read as discrimination of the
//! edit. The state is observed only by a test that reads the container or
//! calls something that reads it.
//!
//! The gap is reported only when static evidence can list every reader from
//! this file. Each condition that cannot be established keeps the existing
//! verdict:
//!
//! - the changed line and the line it replaced both record into the same
//!   single-underscore `self._name`, so readers are expected in this file,
//!   and neither recorded argument calls, assigns, awaits or yields, so the
//!   edit cannot change other state the result may carry;
//! - the owner is an undecorated, non-dunder method of a class with no bases,
//!   keywords or decorators, so no inherited method reads the container;
//! - the container is seeded in `__init__` by a fresh empty collection and
//!   nowhere outside a function body, so no caller holds an alias of it;
//! - the owner names the container on the changed line only, never hands
//!   `self` on, and is not itself reached from a reader, so its result does
//!   not carry the state;
//! - no dunder method reads the container, since Python invokes those through
//!   syntax, and the file uses no dynamic attribute access;
//! - no oracle-eligible related test uses a fixture, a setup receiver or a
//!   value helper, inspects attributes by name (`vars(c)`), imports a reader
//!   under another name, lets a name it binds escape other than through an
//!   attribute access (`dump(c)`, `[c]`, `other = c`; a function in another
//!   module may read the container), calls a method of its own
//!   test class other than an assertion, or names the container or a reader.
//!
//! A test that calls a reader keeps the existing verdict when that read
//! can distinguish the edit. A reader that projects only the container's
//! size (`len(self._seen)`, or a caller of such a reader) cannot confirm
//! an edit that records one value either way (#16569): the gate then
//! reports the same gap, naming the size-only observation.
//!
//! Readers are found by whole-word name over the file's functions and methods
//! and closed over same-file callers. That over-approximates, which only
//! keeps the existing verdict more often.

use super::PythonOwner;
use super::effect_alignment::self_attribute_mutation;
use super::module_constants::mentions_identifier;
use super::related_tests::PythonRelatedCandidate;
use super::static_limits::is_simple_python_identifier;
use crate::domain::OwnerKind;

/// Why a recorded-container edit is not discriminated.
pub(super) struct SelfContainerGap {
    pub(super) discriminator: String,
    pub(super) reason: String,
    /// The assertion to add, as one sentence.
    pub(super) advice: String,
}

/// Fresh empty collections: a seed no caller can alias.
const FRESH_SEEDS: [&str; 7] = [
    "[]",
    "{}",
    "set()",
    "list()",
    "dict()",
    "deque()",
    "collections.deque()",
];

/// Spellings that read or write attributes by name, which a word search for
/// the container cannot follow.
const DYNAMIC_ACCESS: [&str; 5] = ["__dict__", "getattr", "setattr", "vars", "__getattr__"];

pub(super) fn python_self_container_reader_gap(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<SelfContainerGap> {
    let new_line = line_text.trim();
    let old_line = old_line_text?.trim();
    let attr = self_attribute_mutation(new_line)?;
    if self_attribute_mutation(old_line) != Some(attr)
        || new_line == old_line
        || !has_inert_argument(new_line)
        || !has_inert_argument(old_line)
        || !attr.starts_with('_')
        || attr.starts_with("__")
        || !matches!(owner.owner_kind, Some(OwnerKind::Method))
        || !owner.decorators.is_empty()
        || is_dunder(&owner.name)
    {
        return None;
    }
    let lines: Vec<&str> = owner_source?.lines().collect();
    let changed = line.checked_sub(1)?;
    if lines.get(changed).map(|text| text.trim()) != Some(new_line) {
        return None;
    }
    // The innermost class around the owner, and nothing between them.
    let class = owners
        .iter()
        .filter(|candidate| {
            candidate.file == owner.file
                && candidate.owner_kind.is_none()
                && !candidate.is_module_owner()
                && candidate.start_line < owner.start_line
                && candidate.end_line >= owner.end_line
        })
        .max_by_key(|candidate| candidate.start_line)?;
    if !class.decorators.is_empty()
        || !is_baseless_class(lines.get(class.start_line.checked_sub(1)?)?.trim())
    {
        return None;
    }
    if lines.iter().any(|text| {
        DYNAMIC_ACCESS
            .iter()
            .any(|word| mentions_identifier(text, word))
    }) {
        return None;
    }
    let functions: Vec<&PythonOwner> = owners
        .iter()
        .filter(|candidate| {
            candidate.file == owner.file
                && candidate.owner_kind.is_some()
                && !candidate.is_module_owner()
        })
        .collect();
    // The innermost function a line sits in.
    let function_at = |index: usize| {
        functions
            .iter()
            .filter(|function| index + 1 >= function.start_line && index < function.end_line)
            .max_by_key(|function| function.start_line)
            .copied()
    };
    let mut seeded = false;
    let mut readers = std::collections::BTreeSet::new();
    for (index, text) in lines.iter().enumerate() {
        if index == changed || !mentions_identifier(text, attr) {
            continue;
        }
        let function = function_at(index)?;
        if function.start_line == owner.start_line {
            // Another read in the owner can reach its result.
            return None;
        }
        if function.name == "__init__"
            && function.start_line > class.start_line
            && function.end_line <= class.end_line
            && is_fresh_seed(text, attr)
        {
            seeded = true;
            continue;
        }
        if is_dunder(&function.name) {
            return None;
        }
        let _ = readers.insert(function.name.as_str());
    }
    if !seeded {
        return None;
    }
    let body = |function: &PythonOwner| {
        lines
            .iter()
            .skip(function.start_line)
            .take(function.end_line.saturating_sub(function.start_line))
    };
    // `self` handed on (`return self`, `notify(self)`) lets a caller read
    // the container without a method of this class.
    if body(owner).any(|text| names_bare_self(text)) {
        return None;
    }
    // `extend`, `extendleft` and `update` iterate their argument, which
    // consumes an iterator the method may still return or read.
    if consumes_argument(new_line, attr) {
        let names: Vec<&str> = [new_line, old_line]
            .iter()
            .flat_map(|text| argument_names(text))
            .collect();
        let shared = (owner.start_line..owner.end_line.min(lines.len()))
            .filter(|index| *index != changed)
            .filter_map(|index| lines.get(index))
            .any(|text| names.iter().any(|name| mentions_identifier(text, name)));
        if shared {
            return None;
        }
    }
    loop {
        let more: Vec<&str> = functions
            .iter()
            .filter(|function| !readers.contains(function.name.as_str()))
            .filter(|function| {
                readers
                    .iter()
                    .any(|reader| body(function).any(|text| mentions_identifier(text, reader)))
            })
            .map(|function| function.name.as_str())
            .collect();
        if more.is_empty() {
            break;
        }
        readers.extend(more);
    }
    if readers.contains(owner.name.as_str()) || readers.iter().any(|reader| is_dunder(reader)) {
        return None;
    }
    // A reader observes the recorded values when its body names the
    // container outside a `len(..)` size projection, or when it calls a
    // reader that does. Every other reader observes only the size.
    let mut value_readers: std::collections::BTreeSet<&str> = readers
        .iter()
        .copied()
        .filter(|name| {
            functions
                .iter()
                .find(|function| function.name == *name)
                .is_some_and(|function| body(function).any(|text| mentions_value(text, attr)))
        })
        .collect();
    loop {
        let more: Vec<&str> = readers
            .iter()
            .copied()
            .filter(|name| !value_readers.contains(name))
            .filter(|name| {
                functions
                    .iter()
                    .find(|function| function.name == *name)
                    .is_some_and(|function| {
                        value_readers
                            .iter()
                            .any(|reader| body(function).any(|text| mentions_identifier(text, reader)))
                    })
            })
            .collect();
        if more.is_empty() {
            break;
        }
        value_readers.extend(more);
    }
    let size_only: std::collections::BTreeSet<&str> =
        readers.difference(&value_readers).copied().collect();
    // One recorded value either way: the old and new lines call the same
    // single-value mutator, so the container's size cannot tell them apart.
    let cardinality_preserving = matches!(
        mutator_of(new_line, attr),
        Some("append" | "appendleft" | "add" | "insert")
    ) && mutator_of(new_line, attr) == mutator_of(old_line, attr);
    let mut size_only_mentioned: Vec<&str> = Vec::new();
    let mut eligible = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .peekable();
    eligible.peek()?;
    for candidate in eligible {
        let test = candidate.test;
        if !test.fixtures.is_empty()
            || !test.setup_receivers.is_empty()
            || !test.value_helpers.is_empty()
            || DYNAMIC_ACCESS
                .iter()
                .any(|word| mentions_identifier(&test.body_text, word))
            || test.imports.iter().any(|import| {
                import.alias != import.imported
                    && readers.contains(
                        import
                            .imported
                            .rsplit('.')
                            .next()
                            .unwrap_or(import.imported.as_str()),
                    )
            })
            || test_local_escapes(&test.body_text)
            || calls_own_helper_method(&test.body_text)
        {
            return None;
        }
        // Naming the container observes its values directly.
        if mentions_identifier(&test.body_text, attr) {
            return None;
        }
        let mentioned: Vec<&str> = readers
            .iter()
            .copied()
            .filter(|reader| mentions_identifier(&test.body_text, reader))
            .collect();
        if !mentioned.is_empty() {
            // A size-only read confirms the edit only when the edit can
            // change the size; otherwise it is the gap this gate reports.
            if !cardinality_preserving
                || !mentioned.iter().all(|reader| size_only.contains(reader))
            {
                return None;
            }
            size_only_mentioned.extend(mentioned);
        }
    }
    let read_by = if readers.is_empty() {
        "nothing in this file reads it".to_string()
    } else {
        format!(
            "it is read through {}",
            readers
                .iter()
                .map(|reader| format!("`{reader}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let reason = if size_only_mentioned.is_empty() {
        format!(
            "no related test reads `self.{attr}` or calls a function that reads it ({read_by}), so the tests pin the result of `{}` without observing what it records",
            owner.name
        )
    } else {
        format!(
            "the related tests only observe the size of `self.{attr}` through {}, and `{}` records one value either way, so that size does not distinguish what it records",
            size_only_mentioned
                .iter()
                .map(|reader| format!("`{reader}`"))
                .collect::<Vec<_>>()
                .join(", "),
            owner.name
        )
    };
    Some(SelfContainerGap {
        discriminator: format!("the values `{}` records in `self.{attr}`", owner.name),
        reason,
        advice: format!(
            "After calling `{}`, assert the values `self.{attr}` holds, not only its size.",
            owner.name
        ),
    })
}

/// The recorded argument only computes a value: no call, assignment
/// expression, `await` or `yield` that could change other state.
fn has_inert_argument(line: &str) -> bool {
    let argument = line
        .split_once('(')
        .and_then(|(_, rest)| rest.rsplit_once(')'))
        .map_or("", |(argument, _)| argument);
    !argument.contains('(')
        && !argument.contains(":=")
        && !mentions_identifier(argument, "await")
        && !mentions_identifier(argument, "yield")
}

/// Whether a name the test binds (`c = Clock(1)`, `with .. as c`,
/// `for c in ..`) escapes: any use other than its binding or an attribute
/// access (`c.tick(2)`) may hand it to a function this file cannot list,
/// as in `dump(c)`, `[c]`, `other = c` or `holder.c = c`.
fn test_local_escapes(body: &str) -> bool {
    let code_lines: Vec<&str> = body
        .lines()
        .map(|line| line.split('#').next().unwrap_or(line))
        .collect();
    let locals: Vec<&str> = code_lines
        .iter()
        .filter_map(|line| {
            let code = line.trim();
            if let Some((_, target)) = code.rsplit_once(" as ") {
                return Some(target.trim_end_matches(':').trim());
            }
            if let Some(rest) = code.strip_prefix("for ") {
                return rest.split_once(" in ").map(|(target, _)| target.trim());
            }
            let (target, value) = code.split_once('=')?;
            let target = target.split(':').next().unwrap_or(target).trim();
            (!value.starts_with('=')).then_some(target)
        })
        .filter(|name| is_simple_python_identifier(name))
        .collect();
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    locals.iter().any(|name| {
        code_lines.iter().any(|line| {
            line.match_indices(name).any(|(start, _)| {
                let before = &line[..start];
                let after = &line[start + name.len()..];
                if before
                    .chars()
                    .next_back()
                    .is_some_and(|ch| is_word(ch) || ch == '.')
                    || after.chars().next().is_some_and(is_word)
                {
                    return false;
                }
                let next = after.trim_start();
                let binding = (before.trim().is_empty()
                    && (next.starts_with(':')
                        || (next.starts_with('=') && !next.starts_with("=="))))
                    || before.trim_end().ends_with(" as")
                    || (before.trim() == "for" && next.starts_with("in "));
                !binding && !next.starts_with('.')
            })
        })
    })
}

/// Whether the test calls `self.name(..)` for a name that is not a
/// `unittest` assertion; such a helper may call a reader.
fn calls_own_helper_method(body: &str) -> bool {
    body.match_indices("self.").any(|(start, _)| {
        let rest = &body[start + "self.".len()..];
        let name_len = rest
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .unwrap_or(rest.len());
        let name = &rest[..name_len];
        !name.is_empty()
            && !name.starts_with("assert")
            && !name.starts_with("fail")
            && rest[name_len..].starts_with('(')
    })
}

/// The mutator a recorded line calls on the container (`append` in
/// `self._seen.append(..)`), when the line has that shape.
fn mutator_of<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    line.split_once(&format!("self.{attr}."))?
        .1
        .split_once('(')
        .map(|(mutator, _)| mutator)
}

/// Whether `text` names the container outside a `len(..)` size projection.
/// `len(self._seen)` observes only how many values are recorded; naming
/// the container anywhere else can observe the values themselves.
fn mentions_value(text: &str, attr: &str) -> bool {
    let mut rest = text;
    let mut stripped = String::with_capacity(text.len());
    while let Some(start) = rest.find("len(") {
        let before_ok = rest[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'));
        if !before_ok {
            stripped.push_str(&rest[..start + 4]);
            rest = &rest[start + 4..];
            continue;
        }
        stripped.push_str(&rest[..start]);
        let args = &rest[start + 4..];
        let mut depth = 1usize;
        let mut end = args.len();
        for (index, ch) in args.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = index + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &args[end..];
    }
    stripped.push_str(rest);
    mentions_identifier(&stripped, attr)
}

/// Whether the recorded call iterates its argument.
fn consumes_argument(line: &str, attr: &str) -> bool {
    let call = format!("self.{attr}.");
    line.split_once(call.as_str())
        .and_then(|(_, rest)| rest.split_once('('))
        .is_some_and(|(mutator, _)| matches!(mutator, "extend" | "extendleft" | "update"))
}

/// The identifiers in the recorded call's argument.
fn argument_names(line: &str) -> impl Iterator<Item = &str> {
    line.split_once('(')
        .and_then(|(_, rest)| rest.rsplit_once(')'))
        .map_or("", |(argument, _)| argument)
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| is_simple_python_identifier(word))
}

fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

/// `self._name = []` or `self._name: T = []`, with nothing after it but a
/// comment.
fn is_fresh_seed(line: &str, attr: &str) -> bool {
    let code = line.split('#').next().unwrap_or(line).trim();
    let Some(rest) = code
        .strip_prefix("self.")
        .and_then(|rest| rest.strip_prefix(attr))
    else {
        return false;
    };
    let rest = rest.trim_start();
    let value = match rest.strip_prefix(':') {
        Some(annotated) => annotated.split_once('=').map(|(_, value)| value),
        None => rest.strip_prefix('='),
    };
    value.is_some_and(|value| FRESH_SEEDS.contains(&value.trim()))
}

/// Whether `line` names `self` other than as the receiver of an attribute.
fn names_bare_self(line: &str) -> bool {
    let code = line.split('#').next().unwrap_or(line);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    code.match_indices("self").any(|(start, _)| {
        let before = code[..start].chars().next_back();
        let after = code[start + 4..].chars().next();
        !before.is_some_and(|ch| is_word(ch) || ch == '.')
            && !after.is_some_and(is_word)
            && after != Some('.')
    })
}

/// `class Name:`, `class Name():` or `class Name(object):`.
fn is_baseless_class(header: &str) -> bool {
    let Some(rest) = header.strip_prefix("class ") else {
        return false;
    };
    let rest = rest.split('#').next().unwrap_or(rest).trim();
    let Some(rest) = rest.strip_suffix(':') else {
        return false;
    };
    match rest.split_once('(') {
        None => is_simple_python_identifier(rest.trim()),
        Some((class, bases)) => {
            is_simple_python_identifier(class.trim())
                && matches!(
                    bases.trim().strip_suffix(')').map(str::trim),
                    Some("" | "object")
                )
        }
    }
}
