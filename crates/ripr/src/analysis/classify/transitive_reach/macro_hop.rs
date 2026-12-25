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
//! around the mention. Every shape read by name only, or not at all, keeps
//! the old allowance ([`MacroHops::any_test`]).

use super::{IMPLICIT_DISPATCH_METHODS, ReachGraph, identifier_runs, is_ascii_ident_byte};
use crate::analysis::facts::TestFact;
use std::collections::{HashMap, HashSet};

/// The macros of the index, read once per graph.
#[derive(Default)]
pub(super) struct MacroIndex<'a> {
    /// Identifier to the macros whose bodies name it.
    naming: HashMap<&'a str, Vec<&'a str>>,
    /// The `fn` items each macro's bodies declare.
    declared: HashMap<&'a str, Vec<DeclaredFn<'a>>>,
    /// Macro name to the production functions whose bodies name it.
    users: HashMap<&'a str, Vec<&'a str>>,
    /// Macros with a definition whose body cannot be read.
    unreadable: Vec<&'a str>,
}

struct DeclaredFn<'a> {
    /// `None` when the invocation supplies the name (`fn $name()`).
    name: Option<&'a str>,
    mentions: HashSet<&'a str>,
}

/// The names one owner is reached through once macro hops are followed.
#[derive(Default)]
pub(super) struct MacroHops<'a> {
    /// Some hop leaves no name to look for in a test: a trait method the
    /// language calls unnamed, or a `fn` the macro's caller names.
    any_test: bool,
    functions: HashSet<&'a str>,
    macros: HashSet<&'a str>,
}

impl MacroHops<'_> {
    pub(super) fn may_run_owner(&self, test: &TestFact) -> bool {
        self.any_test
            || test.generated.is_some()
            || identifier_runs(&test.body).any(|name| self.macros.contains(name))
            || test.calls.iter().any(|call| {
                // A test's own signature line is a call fact of its name.
                call.name != test.name && self.functions.contains(call.name.as_str())
            })
    }
}

impl<'a> ReachGraph<'a> {
    /// Every function and macro name `owner_name` may run under, at any
    /// depth, over call names and macro bodies.
    pub(super) fn macro_hops(&self, owner_name: &str) -> MacroHops<'a> {
        let mut hops = MacroHops::default();
        if !owner_name.bytes().all(is_ascii_ident_byte) {
            hops.any_test = true;
            return hops;
        }
        let index = self.macro_index.get_or_init(|| self.read_macros());
        let mut names: Vec<&str> = vec![owner_name];
        let mut macros: Vec<&'a str> = index.unreadable.clone();
        hops.macros.extend(&macros);
        loop {
            // Both a function name and a macro name reach the macros whose
            // bodies hold them; only a function name has callers.
            let mention = if let Some(name) = names.pop() {
                for caller in self.callers.get(name).into_iter().flatten().copied() {
                    hops.reach_function(caller, &mut names);
                }
                name
            } else if let Some(name) = macros.pop() {
                for user in index.users.get(name).into_iter().flatten().copied() {
                    hops.reach_function(user, &mut names);
                }
                name
            } else {
                return hops;
            };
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
                            hops.any_test |= IMPLICIT_DISPATCH_METHODS.contains(&name);
                            hops.reach_function(name, &mut names);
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
        for function in self.by_name.values().flatten() {
            let named: HashSet<&str> = identifier_runs(&function.body).collect();
            for name in named {
                if let Some((&macro_name, _)) = self.macro_definitions.get_key_value(name) {
                    index
                        .users
                        .entry(macro_name)
                        .or_default()
                        .push(function.name.as_str());
                }
            }
        }
        index
    }
}

impl<'a> MacroHops<'a> {
    fn reach_function<'n>(&mut self, name: &'a str, frontier: &mut Vec<&'n str>)
    where
        'a: 'n,
    {
        if self.functions.insert(name) {
            frontier.push(name);
        }
    }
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
        let word = (start == 0 || !is_ascii_ident_byte(bytes[start - 1]))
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
            .take_while(|byte| is_ascii_ident_byte(**byte))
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
            mentions: identifier_runs(item).collect(),
        });
    }
    functions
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
