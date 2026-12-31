//! Which tests may run an owner through a workspace `macro_rules!` body
//! (#21005, RIPR-SPEC-0094 Part A).
//!
//! The name walk cannot see a hop a macro body makes (`mac!()` expanding to
//! `half(1)`). That blindness belongs to the tests with such a hop on their
//! way to the owner. It used to be read as every test's, so a macro nobody
//! invokes let any assertion in the owner's file supply its oracle.
//!
//! A macro carries the walk when its body names the owner or a name already
//! reached. It passes reach to what expands or uses it: a function or test
//! naming the macro, another macro naming it, and each `fn` its body declares
//! around the mention. Past a macro a function also passes reach where it is
//! only named (`map(one)`), as do a `use .. as` name and a `const` or `static`
//! whose text names it. Every shape read by name only, or not at all, keeps
//! the old allowance ([`MacroHops::any_test`]).

use super::{
    IMPLICIT_DISPATCH_METHODS, ReachGraph, identifier_runs, is_name_byte,
    test_call_is_own_fn_declaration,
};
use crate::analysis::facts::{FunctionContainer, TestFact};
use std::collections::{HashMap, HashSet};

/// The macros of the index, read once per graph.
#[derive(Default)]
pub(super) struct MacroIndex<'a> {
    /// Identifier to the macros whose bodies name it.
    naming: HashMap<&'a str, Vec<&'a str>>,
    /// The `fn` items each macro's bodies declare.
    declared: HashMap<&'a str, Vec<DeclaredFn<'a>>>,
    /// Macro, function or carried name to the production functions whose
    /// bodies name it.
    users: HashMap<&'a str, Vec<&'a str>>,
    /// Identifier to the names a `use .. as` gives it, and to the constants
    /// whose text holds it. `None` when a macro's caller supplies the name.
    carried: HashMap<&'a str, Vec<Option<&'a str>>>,
    /// Macros with a definition whose body cannot be read.
    unreadable: Vec<&'a str>,
}

struct DeclaredFn<'a> {
    /// `None` when the invocation supplies the name (`fn $name()`).
    name: Option<&'a str>,
    /// Declared in an `impl Trait for Type`, so code outside the workspace
    /// may run it under another name.
    in_trait_impl: bool,
    mentions: HashSet<&'a str>,
}

/// The names one owner is reached through once macro hops are followed.
#[derive(Default)]
pub(super) struct MacroHops<'a> {
    /// Some hop leaves no name to look for in a test: a trait method the
    /// language calls unnamed, or a `fn` the macro's caller names.
    any_test: bool,
    /// Function and constant names, each with whether a macro is on its way
    /// to the owner.
    functions: HashMap<&'a str, bool>,
    macros: HashSet<&'a str>,
}

impl MacroHops<'_> {
    pub(super) fn may_run_owner(&self, test: &TestFact) -> bool {
        self.any_test
            || test.generated.is_some()
            || identifier_runs(&test.body).any(|name| {
                self.macros.contains(name)
                    || (name != test.name && self.functions.get(name) == Some(&true))
            })
            || test.calls.iter().any(|call| {
                // A test's own signature line is a call fact of its name, but
                // a test may also call a production function of that name.
                self.functions.contains_key(call.name.as_str())
                    && !test_call_is_own_fn_declaration(test, call)
            })
    }
}

impl<'a> ReachGraph<'a> {
    /// Every function and macro name `owner_name` may run under, at any
    /// depth, over call names and macro bodies.
    pub(super) fn macro_hops(&self, owner_name: &str) -> MacroHops<'a> {
        let mut hops = MacroHops::default();
        if !owner_name.bytes().all(is_name_byte) {
            hops.any_test = true;
            return hops;
        }
        let index = self.macro_index.get_or_init(|| self.read_macros());
        let mut names: Vec<(&str, bool)> = vec![(owner_name, false)];
        let mut macros: Vec<&'a str> = index.unreadable.clone();
        hops.macros.extend(&macros);
        loop {
            // Both a function name and a macro name reach the macros whose
            // bodies hold them; only a function name has callers.
            let (mention, past_macro) = if let Some((name, past_macro)) = names.pop() {
                for caller in self.callers.get(name).into_iter().flatten().copied() {
                    hops.reach_function(caller, past_macro, &mut names);
                }
                (name, past_macro)
            } else if let Some(name) = macros.pop() {
                (name, true)
            } else {
                return hops;
            };
            if past_macro {
                for user in index.users.get(mention).into_iter().flatten().copied() {
                    hops.reach_function(user, true, &mut names);
                }
                // Code outside the workspace runs a trait method under
                // another name (`parse` runs `from_str`).
                hops.any_test |= self
                    .by_name
                    .get(mention)
                    .into_iter()
                    .flatten()
                    .any(|function| {
                        matches!(function.item.container, FunctionContainer::TraitImpl { .. })
                    });
                for carried in index.carried.get(mention).into_iter().flatten().copied() {
                    match carried {
                        Some(name) => {
                            hops.reach_function(name, true, &mut names);
                            if hops.macros.insert(name) {
                                macros.push(name);
                            }
                        }
                        None => hops.any_test = true,
                    }
                }
            } else if index
                .carried
                .get(mention)
                .is_some_and(|names| names.contains(&None))
            {
                hops.any_test = true;
            }
            for macro_name in index.naming.get(mention).into_iter().flatten().copied() {
                if hops.macros.insert(macro_name) {
                    macros.push(macro_name);
                }
                for function in index.declared.get(macro_name).into_iter().flatten() {
                    if !function.mentions.contains(mention) {
                        continue;
                    }
                    match function.name {
                        Some(name) => {
                            hops.any_test |=
                                function.in_trait_impl || IMPLICIT_DISPATCH_METHODS.contains(&name);
                            hops.reach_function(name, true, &mut names);
                        }
                        None => hops.any_test = true,
                    }
                }
            }
            if hops.any_test {
                return hops;
            }
        }
    }

    fn read_macros(&self) -> MacroIndex<'a> {
        let mut index = MacroIndex::default();
        for (&macro_name, definitions) in &self.macro_definitions {
            let mut mentions: HashSet<&'a str> = HashSet::new();
            for definition in definitions {
                let Some(body) = *definition else {
                    index.unreadable.push(macro_name);
                    continue;
                };
                mentions.extend(identifier_runs(body));
                index
                    .declared
                    .entry(macro_name)
                    .or_default()
                    .extend(declared_fns(body));
            }
            for mention in mentions {
                index.naming.entry(mention).or_default().push(macro_name);
            }
        }
        for file in self.index.files().values() {
            read_carried(&file.data().source, &mut index.carried);
        }
        // Names no indexed function has: a `use .. as` name, a constant and a
        // function a macro declares.
        let unindexed_names: HashSet<&'a str> = index
            .carried
            .values()
            .flatten()
            .copied()
            .chain(
                index
                    .declared
                    .values()
                    .flatten()
                    .map(|function| function.name),
            )
            .flatten()
            .collect();
        for function in self.by_name.values().flatten() {
            let named: HashSet<&'a str> = identifier_runs(&function.body).collect();
            for name in named {
                if name != function.name
                    && (self.macro_definitions.contains_key(name)
                        || self.by_name.contains_key(name)
                        || unindexed_names.contains(name))
                {
                    index
                        .users
                        .entry(name)
                        .or_default()
                        .push(function.name.as_str());
                }
            }
        }
        index
    }
}

impl<'a> MacroHops<'a> {
    fn reach_function<'n>(
        &mut self,
        name: &'a str,
        past_macro: bool,
        frontier: &mut Vec<(&'n str, bool)>,
    ) where
        'a: 'n,
    {
        let known = self.functions.get(name).copied();
        if known.is_none() || (past_macro && known == Some(false)) {
            self.functions.insert(name, past_macro);
            frontier.push((name, past_macro));
        }
    }
}

/// Adds the names `source` gives to others: `use a::b as c;` gives `b` the
/// name `c`, and `const T: .. = [b];` carries `b` under `T`. Macro bodies are
/// part of the text, and a name such as `$n` is one their caller supplies.
fn read_carried<'a>(source: &'a str, carried: &mut HashMap<&'a str, Vec<Option<&'a str>>>) {
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    let bytes = masked.as_bytes();
    for keyword in ["use", "const", "static"] {
        for (start, _) in masked.match_indices(keyword) {
            let after = start + keyword.len();
            if (start > 0 && is_name_byte(bytes[start - 1]))
                || !bytes.get(after).is_some_and(u8::is_ascii_whitespace)
            {
                continue;
            }
            // Masking keeps every byte offset, so the source slices the same.
            let Some(item) = source.get(after..statement_end(bytes, after)) else {
                continue;
            };
            if keyword == "use" {
                let words: Vec<&str> = item
                    .split(|character: char| {
                        !(crate::analysis::is_name_letter(character)
                            || character == '_'
                            || character == '$')
                    })
                    .filter(|word| !word.is_empty())
                    .collect();
                for window in words.windows(3) {
                    if let [name, "as", alias] = window {
                        carried
                            .entry(name)
                            .or_default()
                            .push((!alias.starts_with('$')).then_some(*alias));
                    }
                }
                continue;
            }
            // `const fn` declares a function, and `*const T` has no value.
            let Some((head, value)) = item.split_once('=') else {
                continue;
            };
            let head = head.trim_start();
            let head = head.strip_prefix("mut ").unwrap_or(head).trim_start();
            let name = identifier_runs(head).next();
            if name == Some("fn") {
                continue;
            }
            let name = name.filter(|_| !head.starts_with('$'));
            for mention in identifier_runs(value) {
                carried.entry(mention).or_default().push(name);
            }
        }
    }
}

/// The `;` that ends the statement at `from`, past any block or array it
/// holds, or the end of the block around it.
fn statement_end(bytes: &[u8], from: usize) -> usize {
    let mut depth = 0_usize;
    for (offset, byte) in bytes.iter().enumerate().skip(from) {
        match byte {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' if depth == 0 => return offset,
            b'}' | b']' | b')' => depth -= 1,
            b';' if depth == 0 => return offset,
            _ => {}
        }
    }
    bytes.len()
}

/// The `fn` items `body` declares, each with the identifiers from its name to
/// its closing brace. An unclosed block runs to the end of the body, and a
/// declaration without a block (`fn half(&self);`) ends at its `;`.
fn declared_fns(body: &str) -> Vec<DeclaredFn<'_>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let bytes = masked.as_bytes();
    let mut functions = Vec::new();
    for (start, _) in masked.match_indices("fn") {
        let after = start + 2;
        let word = (start == 0 || !is_name_byte(bytes[start - 1]))
            && bytes.get(after).is_some_and(u8::is_ascii_whitespace);
        if !word {
            continue;
        }
        let Some(name_start) = masked[after..]
            .find(|character: char| !character.is_whitespace())
            .map(|offset| after + offset)
        else {
            continue;
        };
        let name_length = bytes[name_start..]
            .iter()
            .take_while(|byte| is_name_byte(**byte))
            .count();
        let end = item_end(bytes, name_start);
        // Masking keeps every byte offset, so the body slices the same.
        let (Some(name), Some(item)) = (
            body.get(name_start..name_start + name_length),
            body.get(name_start + name_length..end),
        ) else {
            continue;
        };
        functions.push(DeclaredFn {
            name: (!name.is_empty()).then_some(name),
            in_trait_impl: in_trait_impl(&masked[..start]),
            mentions: identifier_runs(item).collect(),
        });
    }
    functions
}

/// Whether the block still open at the end of `before` is the body of an
/// `impl Trait for Type`.
fn in_trait_impl(before: &str) -> bool {
    let mut depth = 0_usize;
    for (open, byte) in before.bytes().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' if depth > 0 => depth -= 1,
            b'{' => {
                let header = before[..open].rsplit(['{', '}', ';']).next();
                let words: Vec<&str> = header.into_iter().flat_map(identifier_runs).collect();
                return words.contains(&"impl") && words.contains(&"for");
            }
            _ => {}
        }
    }
    false
}

fn item_end(bytes: &[u8], from: usize) -> usize {
    let mut depth = 0_usize;
    for (offset, byte) in bytes.iter().enumerate().skip(from) {
        match byte {
            b'{' => depth += 1,
            b'}' if depth <= 1 => return offset,
            b'}' => depth -= 1,
            // `[u8; 4]` in a signature also holds one, so the rest of the
            // body stands in for a declaration that has a block after it.
            b';' if depth == 0 && !signature_continues(&bytes[offset..]) => return offset,
            _ => {}
        }
    }
    bytes.len()
}

/// Whether the `;` that starts `rest` sits inside an array type.
fn signature_continues(rest: &[u8]) -> bool {
    rest.iter()
        .find(|byte| matches!(byte, b'[' | b']' | b'{' | b'}'))
        .is_some_and(|byte| *byte == b']')
}
