//! Whether the lines a change removes leave the old code without a second
//! source of the literal (RIPR-SPEC-0247 rule 7).
//!
//! The rest of the rule reads the code after the change. The old code is that
//! code plus these lines, so a removed `position = FALLBACK` default, or a
//! removed `init(devtools)`, handed the mock the literal before the change.
//! To do that a line must name the value, the instance, the method, the class
//! or the owner. Such a line refuses the credit unless it has one of the few
//! forms that only pass the value on.

use super::super::super::classifier::ts_mask_literals_and_comments;
use super::super::identifier_offsets;
use super::{is_name, is_path, spellings, string_content};

/// The names of the changed call.
pub(super) struct ChangedCall<'a> {
    pub(super) receiver: &'a str,
    pub(super) method: &'a str,
    pub(super) value: &'a str,
    pub(super) literal: &'a str,
    /// The owner, the class and the parts of the value.
    pub(super) others: Vec<&'a str>,
}

impl ChangedCall<'_> {
    /// Whether none of the `removed` lines can hand the method the literal.
    pub(super) fn is_the_only_source(&self, removed: &[String]) -> bool {
        // `const pos = props.position;`
        let copies: Vec<&str> = removed.iter().filter_map(|line| self.copy(line)).collect();
        let mut names = vec![self.receiver, self.method];
        names.extend(&self.others);
        names.extend(&copies);
        removed.iter().all(|line| {
            let line = line.trim();
            spellings(line, self.literal) == 0
                && !is_bare_import(line)
                && (is_comment(line)
                    || !mentions(line, &names)
                    || self.reads_a_member(line, &names)
                    || is_dependency_list(line)
                    || self.passes_on(line, &copies))
        })
    }

    /// The name that `const name = value` binds.
    fn copy<'l>(&self, line: &'l str) -> Option<&'l str> {
        let (name, bound) = without_semicolon(line)
            .strip_prefix("const ")?
            .split_once('=')?;
        let name = name.trim();
        (is_name(name) && name != self.receiver && bound.trim() == self.value).then_some(name)
    }

    /// [`Self::copy`], or `const name = props.other`, which leaves the value
    /// where it is.
    fn reads_a_member(&self, line: &str, names: &[&str]) -> bool {
        self.copy(line).is_some()
            || without_semicolon(line)
                .strip_prefix("const ")
                .and_then(|binding| binding.split_once('='))
                .is_some_and(|(name, bound)| {
                    let (name, bound) = (name.trim(), bound.trim());
                    is_name(name)
                        && !names.contains(&name)
                        && is_path(bound)
                        && bound.contains('.')
                        && !mentions(bound, &[self.receiver, self.method])
                })
    }

    /// `if (value) {`, `receiver.method(value)`, or both on one line.
    fn passes_on(&self, line: &str, copies: &[&str]) -> bool {
        let Some(rest) = line.strip_prefix("if (") else {
            return self.is_call(line, copies);
        };
        let Some((tested, then)) = rest.split_once(')') else {
            return false;
        };
        let then = then.trim();
        let then = then.strip_prefix('{').map_or(then, |block| {
            let block = block.trim();
            block.strip_suffix('}').unwrap_or(block).trim()
        });
        is_path(tested.trim_start_matches('!'))
            && (matches!(then, "" | "return" | "return;") || self.is_call(then, copies))
    }

    /// `receiver.method(value)`, or another method of the receiver with a
    /// value and maybe a default.
    fn is_call(&self, call: &str, copies: &[&str]) -> bool {
        let Some((method, argument)) = without_semicolon(call)
            .strip_prefix(self.receiver)
            .and_then(|call| call.strip_prefix('.'))
            .and_then(|call| call.strip_suffix(')'))
            .and_then(|call| call.split_once('('))
        else {
            return false;
        };
        let argument = argument.trim();
        if method == self.method {
            return argument == self.value || copies.contains(&argument);
        }
        let value = ["||", "??"]
            .into_iter()
            .find_map(|operator| argument.split_once(operator))
            .filter(|(_, default)| {
                let default = default.trim();
                matches!(default, "true" | "false" | "[]") || string_content(default).is_some()
            })
            .map_or(argument, |(value, _)| value.trim());
        is_name(method) && is_path(value)
    }
}

/// Whether the lines the change removes from another module leave it without
/// a way to reach the class, the method or the owner: they name none of them
/// and load nothing.
pub(super) fn reached_nothing(removed: &[String], names: &[&str]) -> bool {
    removed.iter().map(|line| line.trim()).all(|line| {
        is_comment(line)
            || (!mentions(line, names) && !mentions(line, &["from", "import", "require"]))
    })
}

/// Text that runs nothing: a comment, or a line inside one.
pub(super) fn is_comment(line: &str) -> bool {
    line.starts_with("* ")
        || line == "*"
        || ts_mask_literals_and_comments(line).trim().is_empty()
            && !line.starts_with(['\'', '"', '`'])
}

fn is_bare_import(line: &str) -> bool {
    line.strip_prefix("import")
        .is_some_and(|rest| rest.trim_start().starts_with(['\'', '"', '(']))
}

fn mentions(line: &str, names: &[&str]) -> bool {
    names
        .iter()
        .any(|name| !identifier_offsets(line, name).is_empty())
}

/// `}, [position, devtools])`, which ends a hook.
fn is_dependency_list(line: &str) -> bool {
    without_semicolon(line)
        .strip_prefix("}, [")
        .and_then(|list| list.strip_suffix("])"))
        .is_some_and(|list| list.split(',').all(|item| is_path(item.trim())))
}

fn without_semicolon(line: &str) -> &str {
    line.trim().trim_end_matches(';').trim_end()
}
