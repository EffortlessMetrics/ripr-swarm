//! A changed value in a container the test made is seen only by a check that
//! can reach it (#21457).
//!
//! `m.set("a", 2)` changed and the test says `const m = new Map(); save(m);`.
//! Then `expect(Math.max(1, 2))`, `expect(m.size)`, `expect(m.get("b"))` and,
//! for a `push`, an element that was there before pass on both versions. An exact check credits
//! an effect it does not name (a log, a counter), so each of them read as a
//! witness.
//!
//! Three facts together show that the value stays in the container: the test
//! makes a plain `Map`, `Set` or array and hands it only to the owner, the
//! owner only ever adds to it, and the changed arguments run no code. If one
//! is not established, the reading stays as it was: another object may ignore
//! the case of a key (`Headers`), add a prefix to it or sum its values.

use super::classifier::{ts_mask_literals_and_comments, ts_single_initializer};
use super::function_replacement::top_level_arguments;
use super::{TypeScriptAssertion, TypeScriptOwner, TypeScriptTest};

/// Methods of a `Map`, a `Set` or an array that only change the container.
const ADDS: [&str; 4] = ["set", "add", "push", "unshift"];
/// How far locals of the test are followed.
const MAX_LOCALS: usize = 4;

/// What an exact check reads instead of the changed value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unseen {
    OtherKey,
    Size,
    OtherElement,
    Elsewhere,
}

/// The changed call, when it writes to its receiver and nothing else.
#[derive(Default)]
pub(super) struct UnseenWrite(Option<ArgumentWrite>);

/// `m.push(1)` on a parameter `m` the owner only adds to.
struct ArgumentWrite {
    owner: String,
    /// The position of the parameter the call writes to.
    position: usize,
    appends: bool,
    keeps_size: bool,
    /// The literal keys that a `set` writes, before and after the change.
    keys: Option<[String; 2]>,
}

impl UnseenWrite {
    pub(super) fn read(old: Option<&str>, new: &str, owner: &TypeScriptOwner) -> Self {
        Self(old.and_then(|old| ArgumentWrite::read(old, new, owner)))
    }

    /// What `assertion` reads instead of the changed value, when it cannot
    /// read that value.
    pub(super) fn missed_by(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
    ) -> Option<Unseen> {
        let observed = assertion.observed_expression.as_deref()?;
        self.0.as_ref()?.missed_by(test, observed)
    }
}

impl ArgumentWrite {
    fn read(old: &str, new: &str, owner: &TypeScriptOwner) -> Option<Self> {
        let (receiver, method, arguments) = plain_call(new)?;
        let (old_receiver, old_method, old_arguments) = plain_call(old)?;
        if (receiver, method) != (old_receiver, old_method)
            || !ADDS.contains(&method)
            || !runs_nothing(arguments)
            || !runs_nothing(old_arguments)
            || !reads_the_same_members(old_arguments, arguments)
        {
            return None;
        }
        let position = owner.params.iter().position(|name| name == receiver)?;
        only_adds_to(owner.source_text.as_deref()?, receiver).then_some(())?;
        let arguments = top_level_arguments(arguments);
        let old_arguments = top_level_arguments(old_arguments);
        let key = |arguments: &[&str]| literal_key(arguments.first()?);
        Some(Self {
            owner: owner.name.clone(),
            position,
            appends: method == "push",
            keeps_size: match method {
                "push" | "unshift" => arguments.len() == old_arguments.len(),
                "set" => arguments.first() == old_arguments.first(),
                _ => false,
            },
            keys: (method == "set")
                .then(|| Some([key(&old_arguments)?, key(&arguments)?]))
                .flatten(),
        })
    }

    fn missed_by(&self, test: &TypeScriptTest, observed: &str) -> Option<Unseen> {
        // `import { Map } from "immutable"` is another class of that name.
        if test
            .imports_in_file
            .iter()
            .any(|import| matches!(import.local.as_str(), "Map" | "Set"))
        {
            return None;
        }
        let body = ts_mask_literals_and_comments(&test.body_text);
        let mut container = None;
        let mut calls = 0;
        for at in roots(&body, &self.owner) {
            // An import, a type argument or the function itself handed on.
            let arguments = arguments_at(&body, at + self.owner.len())?;
            let given = top_level_arguments(arguments).get(self.position).copied()?;
            if !is_container(given) {
                if !is_name(given) || container.is_some_and(|known| known != given) {
                    return None;
                }
                container = Some(given);
            }
            calls += 1;
        }
        if calls == 0 {
            return None;
        }
        let observed_code = ts_mask_literals_and_comments(observed);
        let Some(container) = container else {
            return self
                .is_elsewhere(test, &observed_code, None, MAX_LOCALS)
                .then_some(Unseen::Elsewhere);
        };
        let made = ts_mask_literals_and_comments(&ts_single_initializer(test, container)?);
        // One mention declares it. Every other one is the owner's argument or
        // starts what an assertion reads.
        let handed_on = roots(&body, container)
            .filter(|at| {
                let before = body[..*at].trim_end();
                !before.ends_with("expect(") && !self.is_owner_argument(&body, *at)
            })
            .count();
        if !is_container(&made) || handed_on != 1 {
            return None;
        }
        if self.is_elsewhere(test, &observed_code, Some(container), MAX_LOCALS) {
            return Some(Unseen::Elsewhere);
        }
        let read = observed.trim().strip_prefix(container)?.trim();
        if matches!(read, ".size" | ".length") {
            return self.keeps_size.then_some(Unseen::Size);
        }
        // `new Map(..)` holds the value under the written key only.
        if let Some(key) = read
            .strip_prefix(".get(")
            .or_else(|| read.strip_prefix(".has("))
        {
            let key = literal_key(key.strip_suffix(')')?)?;
            return (!self.keys.as_ref()?.contains(&key)).then_some(Unseen::OtherKey);
        }
        let index = read
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .or_else(|| {
                read.strip_prefix(".at(")
                    .and_then(|rest| rest.strip_suffix(')'))
            })?;
        let index: usize = index.trim().parse().ok()?;
        (self.appends && index < element_count(&made)?).then_some(Unseen::OtherElement)
    }

    fn is_owner_argument(&self, body: &str, at: usize) -> bool {
        roots(body, &self.owner).any(|owner| {
            let start = owner + self.owner.len();
            arguments_at(body, start)
                .is_some_and(|arguments| (start..start + arguments.len() + 2).contains(&at))
        })
    }

    /// Whether the test imports `name` from the module it imports the owner
    /// from. `build()` beside `save(m)` may call `save` itself.
    fn shares_a_module_with(&self, test: &TypeScriptTest, name: &str) -> bool {
        let sources = |local: &'_ str| {
            test.imports_in_file
                .iter()
                .filter(move |import| import.local == local)
                .map(|import| import.source.as_str())
                .collect::<Vec<_>>()
        };
        let owner = sources(&self.owner);
        sources(name).iter().any(|source| owner.contains(source))
    }

    /// Whether `code` reads neither the container nor a result of the owner.
    fn is_elsewhere(
        &self,
        test: &TypeScriptTest,
        code: &str,
        container: Option<&str>,
        depth: usize,
    ) -> bool {
        // An assertion on nothing but a literal is read by its own rule.
        let mut names = names(code).peekable();
        names.peek().is_some()
            && names.all(|(at, name)| {
                if code[..at].trim_end().ends_with('.') || name == "new" {
                    return true;
                }
                if name == self.owner
                    || Some(name) == container
                    || name == "this"
                    || self.shares_a_module_with(test, name)
                {
                    return false;
                }
                let declared = test
                    .scope_bindings
                    .iter()
                    .any(|binding| binding.name == name)
                    || roots(&ts_mask_literals_and_comments(&test.body_text), name).any(|at| {
                        let before = test.body_text.get(..at).unwrap_or_default().trim_end();
                        ["const", "let", "var"]
                            .iter()
                            .any(|keyword| before.ends_with(keyword))
                    });
                if !declared {
                    return true;
                }
                depth > 0
                    && ts_single_initializer(test, name).is_some_and(|made| {
                        let made = ts_mask_literals_and_comments(&made);
                        self.is_elsewhere(test, &made, container, depth - 1) || names_nothing(&made)
                    })
            })
    }
}

/// Whether the owner's text names `parameter` once in its head, and after that
/// only to add something to it in a statement of its own.
fn only_adds_to(source: &str, parameter: &str) -> bool {
    let code = ts_mask_literals_and_comments(source);
    let mut mentions = roots(&code, parameter);
    let Some(head) = mentions.next() else {
        return false;
    };
    // The body starts behind the head, so a mention there is in no `{`.
    if !code[..head].trim_end().ends_with(['(', ',']) {
        return false;
    }
    mentions.all(|at| {
        let before = &code[..at];
        let starts = before.trim_end().ends_with(['{', '}', ';', ')'])
            && !before.trim_end().ends_with("${")
            || before.rsplit_once('\n').is_some_and(|(above, indent)| {
                indent.trim().is_empty() && above.trim_end().ends_with(['\'', '"', ']'])
            });
        let Some(call) = code[at + parameter.len()..].strip_prefix('.') else {
            return false;
        };
        let method = names(call).next().filter(|(at, _)| *at == 0);
        starts
            && method.is_some_and(|(_, method)| {
                ADDS.contains(&method)
                    && arguments_at(call, method.len()).is_some_and(|arguments| {
                        let rest = &call[method.len() + arguments.len() + 2..];
                        let next = rest.trim_start();
                        // The result goes nowhere.
                        next.is_empty()
                            || next.starts_with([';', '}'])
                            || rest
                                .trim_start_matches([' ', '\t'])
                                .starts_with(['\r', '\n'])
                                && next.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
                    })
            })
    })
}

/// `receiver.method(arguments)` as a whole statement on one name.
fn plain_call(line: &str) -> Option<(&str, &str, &str)> {
    let call = line.trim().trim_end_matches(';').trim_end();
    let (callee, rest) = call.split_once('(')?;
    let (receiver, method) = callee.split_once('.')?;
    let arguments = arguments_at(call, callee.len())?;
    (is_name(receiver) && is_name(method) && rest.len() == arguments.len() + 1)
        .then_some((receiver, method, arguments))
}

/// The text between the `(` at `at` and its `)`.
pub(super) fn arguments_at(code: &str, at: usize) -> Option<&str> {
    let inner = code.get(at..)?.strip_prefix('(')?;
    let mask = ts_mask_literals_and_comments(inner);
    let mask = if mask.len() == inner.len() {
        &mask
    } else {
        inner
    };
    let mut depth = 0usize;
    for (offset, ch) in mask.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => return inner.get(..offset),
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

/// The text of a string literal without escapes.
fn literal_key(text: &str) -> Option<String> {
    let text = text.trim();
    let quote = text.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    let key = text.get(1..)?.strip_suffix(quote)?;
    (!key.contains([quote, '\\'])).then(|| key.to_string())
}

/// Names, literals and member reads: nothing that calls, assigns or spreads.
fn runs_nothing(arguments: &str) -> bool {
    let code = ts_mask_literals_and_comments(arguments);
    !code.contains(['(', '=', '`'])
        && !code.contains("...")
        && !code.contains("++")
        && !code.contains("--")
        && names(&code).all(|(_, name)| !matches!(name, "await" | "yield" | "new" | "delete"))
}

/// Whether both versions read the same members, in the same way. A member read
/// can throw (`u.address.city` where `u?.address?.city` did not) or run a
/// getter, and then any check of the test may see the change. A condition
/// decides whether the read runs at all.
fn reads_the_same_members(old: &str, new: &str) -> bool {
    let (old, new) = (member_reads(old), member_reads(new));
    old == new && !old.is_some_and(|(_, conditional)| conditional)
}

/// The member chains of `arguments`, sorted, and whether a condition is beside
/// them. `None` without a member.
fn member_reads(arguments: &str) -> Option<(Vec<String>, bool)> {
    let masked = ts_mask_literals_and_comments(arguments);
    let mut reads = Vec::new();
    let mut end = 0;
    for (start, _) in names(&masked) {
        if start < end {
            continue;
        }
        end = chain_end(&masked, start);
        let written = arguments.get(start..end).unwrap_or(&masked[start..end]);
        if written.contains(['.', '[']) {
            reads.push(written.split_whitespace().collect());
        }
    }
    reads.sort();
    let conditional = masked.replace("?.", ".").contains(['?', '&', '|']);
    (!reads.is_empty()).then_some((reads, conditional))
}

/// The end of the name at `start` with every `.member`, `?.member` and
/// `[index]` behind it.
fn chain_end(code: &str, start: usize) -> usize {
    let is_part = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
    let mut depth = 0usize;
    let mut end = start;
    for (at, ch) in code[start..].char_indices() {
        let rest = code[start + at + ch.len_utf8()..].trim_start();
        match ch {
            '[' => depth += 1,
            ']' if depth == 0 => break,
            ']' => depth -= 1,
            _ if depth > 0 || is_part(ch) || ch == '.' => {}
            '?' if rest.starts_with('.') => {}
            '!' if rest.starts_with(['.', '[']) => {}
            _ if ch.is_whitespace() && (rest.starts_with('.') || rest.starts_with("?.")) => {}
            _ if ch.is_whitespace() && code[..start + at].trim_end().ends_with('.') => {}
            _ => break,
        }
        end = start + at + ch.len_utf8();
    }
    end
}

/// `new Map(..)`, `new Set(..)` or `[..]` from values that name nothing.
fn is_container(made: &str) -> bool {
    let made = made.trim();
    if made.starts_with('[') {
        return made.ends_with(']') && names_nothing(made);
    }
    let Some(built) = made.strip_prefix("new ").map(str::trim_start) else {
        return false;
    };
    let class = built
        .split(|ch: char| !ch.is_alphanumeric())
        .next()
        .unwrap_or_default();
    let Some((types, _)) = built.split_once('(') else {
        return false;
    };
    let plain = types == class || (types[class.len()..].starts_with('<') && types.ends_with('>'));
    matches!(class, "Map" | "Set")
        && plain
        && arguments_at(built, types.len()).is_some_and(|arguments| {
            types.len() + arguments.len() + 2 == built.len() && names_nothing(arguments)
        })
}

/// The elements of a masked array literal.
fn element_count(made: &str) -> Option<usize> {
    let elements = made.trim().strip_prefix('[')?.strip_suffix(']')?;
    (!elements.contains("...")).then(|| top_level_arguments(elements).len())
}

fn names_nothing(code: &str) -> bool {
    names(code).all(|(_, name)| matches!(name, "true" | "false" | "null" | "undefined"))
}

pub(super) fn is_name(text: &str) -> bool {
    names(text).next() == Some((0, text))
}

/// The identifiers of masked `code`, with their offsets.
pub(super) fn names(code: &str) -> impl Iterator<Item = (usize, &str)> {
    let is_part = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let rest = code.get(at..)?;
            let start = at + rest.find(is_part)?;
            let word = code.get(start..)?;
            let word = &word[..word.find(|ch| !is_part(ch)).unwrap_or(word.len())];
            at = start + word.len();
            if !word.starts_with(|ch: char| ch.is_ascii_digit()) {
                return Some((start, word));
            }
        }
    })
}

/// Where masked `code` reads the name `name` itself, not a member called so.
pub(super) fn roots<'a>(code: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    names(code).filter_map(move |(at, word)| {
        let before = code[..at].trim_end();
        (word == name && (!before.ends_with('.') || before.ends_with("..."))).then_some(at)
    })
}

#[cfg(test)]
mod tests;
