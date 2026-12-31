//! Whether an assertion's own calls take another exit than a changed
//! `Err(..)` return (#22209).
//!
//! `assert_eq!(check(98), Err(E::Bad))` cannot notice that the return under
//! `if x == 2` now also gives `E::Bad`: the guard before it returns the same
//! variant first. The owner is read once more with the changed error replaced
//! by a marker, and each literal call in the assertion is run on it. A result
//! other than the marker means that the changed return never ran, whichever
//! error the assertion names.
//!
//! The call may name the owner, a method of any receiver (the reading refuses
//! an owner that uses `self`), or the entry of a helper chain whose callers
//! are single calls. Everything else answers `false`: no evidence.

use super::helper_transfer::HelperChain;
use super::owner_value::{ClosedOwner, integer_call_arguments};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, OracleFact};

/// The owner with its changed error return marked.
pub(in crate::analysis) struct SkippedErrorReturn {
    name: String,
    marked: ClosedOwner,
    entry: Option<Entry>,
}

/// The function at the top of the helper chain, and what the owner receives
/// when it is called.
struct Entry {
    name: String,
    parameters: usize,
    arguments: Vec<Passed>,
}

#[derive(Clone)]
enum Passed {
    Parameter(usize),
    Literal(i128),
}

impl SkippedErrorReturn {
    /// `None` when the changed line is not a whole `Err(..)` result, or the
    /// owner is outside the closed integer reading.
    pub(in crate::analysis) fn read(
        owner: &FunctionSummary,
        changed_line: usize,
        chain: Option<&HelperChain>,
    ) -> Option<Self> {
        let definition = mask_comments_and_strings(&owner.body);
        let mut lines: Vec<String> = definition.lines().map(str::to_string).collect();
        let line = lines.get_mut(changed_line)?;
        *line = marked_line(line)?;
        let definition = without_receiver(&lines.join("\n"), &owner.name)?;
        let marked = ClosedOwner::read_ints(&definition, &owner.name)?;
        Some(Self {
            name: owner.name.clone(),
            marked,
            entry: chain.and_then(|chain| Entry::read(&owner.name, chain)),
        })
    }

    /// Whether the assertion's compared operands call the owner, and no such call runs the
    /// changed return.
    pub(in crate::analysis) fn skipped_by(&self, assertion: &OracleFact) -> bool {
        // A call in the message only builds the text of a failure.
        let compared = super::reveal::return_confirmation_operands(&assertion.text);
        let text = mask_comments_and_strings(compared.as_deref().unwrap_or(&assertion.text));
        let Some(mut calls) = literal_calls(&text, &self.name) else {
            return false;
        };
        if let Some(entry) = self.entry.as_ref().filter(|entry| entry.name != self.name) {
            let Some(entry_calls) = literal_calls(&text, &entry.name) else {
                return false;
            };
            for call in entry_calls {
                let Some(call) = entry.passed(&call) else {
                    return false;
                };
                calls.push(call);
            }
        }
        !calls.is_empty()
            && calls
                .iter()
                .all(|arguments| self.marked.returns_without_marker(arguments))
    }
}

impl Entry {
    fn read(owner: &str, chain: &HelperChain) -> Option<Self> {
        let mut hops = chain.hops.iter().rev();
        let top = hops.next()?;
        let parameters = super::call_parameter_names(&top.caller);
        let mut arguments: Vec<Passed> = (0..parameters.len()).map(Passed::Parameter).collect();
        let mut callee_names = chain
            .hops
            .iter()
            .rev()
            .skip(1)
            .map(|hop| hop.caller.name.as_str())
            .chain([owner]);
        for hop in std::iter::once(top).chain(hops) {
            let callee = callee_names.next()?;
            if hop.reach_only()
                || hop.receiver.is_some()
                || !is_single_call(&hop.caller.body, callee, &hop.arguments)
            {
                return None;
            }
            let names = super::call_parameter_names(&hop.caller);
            if names.len() != arguments.len() {
                return None;
            }
            arguments = hop
                .arguments
                .iter()
                .map(|argument| {
                    let argument = argument.trim();
                    match names.iter().position(|name| name == argument) {
                        Some(at) => arguments.get(at).cloned(),
                        None => argument.parse().ok().map(Passed::Literal),
                    }
                })
                .collect::<Option<_>>()?;
        }
        Some(Self {
            name: top.caller.name.clone(),
            parameters: parameters.len(),
            arguments,
        })
    }

    fn passed(&self, call: &[i128]) -> Option<Vec<i128>> {
        if call.len() != self.parameters {
            return None;
        }
        self.arguments
            .iter()
            .map(|argument| match argument {
                Passed::Parameter(at) => call.get(*at).copied(),
                Passed::Literal(value) => Some(*value),
            })
            .collect()
    }
}

/// `return Err(..);`, `Err(..)` or `Err(..),` alone on its line, with the
/// error replaced by `None`, which no other exit of a `Result` can write.
fn marked_line(line: &str) -> Option<String> {
    let code = line.trim();
    let (head, value) = match code.strip_prefix("return ") {
        Some(value) => ("return ", value.trim_start()),
        None => ("", code),
    };
    let close = 3 + closing_parenthesis(value.strip_prefix("Err")?)?;
    let rest = value.get(close + 1..)?;
    matches!(rest, "" | ";").then(|| format!("{head}None{rest}"))
}

/// The offset of the `)` that closes the `(` `text` starts with.
fn closing_parenthesis(text: &str) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The definition with a leading `self` parameter removed. A body that uses
/// `self` stays outside the closed reading.
fn without_receiver(definition: &str, name: &str) -> Option<String> {
    let open = definition.find(&format!("fn {name}("))? + "fn (".len() + name.len();
    let (head, parameters) = definition.split_at_checked(open)?;
    let mut rest = parameters.trim_start();
    rest = rest.strip_prefix('&').unwrap_or(rest).trim_start();
    rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
    let Some(after) = rest.strip_prefix("self") else {
        return Some(definition.to_string());
    };
    let after = after.trim_start();
    match after.strip_prefix(',') {
        Some(after) => Some(format!("{head}{after}")),
        None if after.starts_with(')') => Some(format!("{head}{after}")),
        // `self: Box<Self>`, or a parameter whose name starts with `self`.
        None => Some(definition.to_string()),
    }
}

/// Whether the caller's whole body is one call of `callee` with `arguments`.
fn is_single_call(body: &str, callee: &str, arguments: &[String]) -> bool {
    let compact = |text: &str| -> String {
        text.chars()
            .filter(|character| !character.is_whitespace())
            .collect()
    };
    let masked = mask_comments_and_strings(body);
    let Some(open) = masked.find('{') else {
        return false;
    };
    let call = format!("{{{callee}({})}}", compact(&arguments.join(",")));
    compact(&masked[open..]) == call
}

/// The integer arguments of every call of `name` in masked `text`; `None`
/// when one of them is not a plain list of integer literals.
fn literal_calls(text: &str, name: &str) -> Option<Vec<Vec<i128>>> {
    let mut calls = Vec::new();
    for (at, _) in text.match_indices(name) {
        let boundary = text[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_alphanumeric() && before != '_');
        let open = at + name.len();
        if !boundary || !text[open..].starts_with('(') {
            continue;
        }
        let close = open + closing_parenthesis(&text[open..])?;
        calls.push(integer_call_arguments(text.get(at..=close)?, name)?);
    }
    Some(calls)
}
