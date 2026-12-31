//! Which doc examples in the changed file run the changed function (#20306).
//!
//! rustdoc runs the example of one public function and nothing else, so
//! sharing a file with the owner is no relation: a library keeps the examples
//! of hundreds of functions in one file. Private helpers are the other side of
//! the same fact. Their usual test is the example of the public function that
//! calls them, so an example stays related when the function it documents
//! reaches the owner through functions of this file, or when its own code
//! names the owner.
//!
//! This decides only whether the example is listed. It supplies no call, no
//! input row and no oracle, so it cannot make a finding `exposed`. Mentions
//! are read by name: a free function is not named by `x.name`, a method is
//! named only by `x.name` or `Type::name`. A name that several functions of
//! the file share is not followed further up, because which one is meant is
//! not established.

use super::{FunctionSummary, RustIndex, TestSummary, is_ident_byte};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionSourceRole};
use std::collections::BTreeMap;

/// The owner and every production function of its file that reaches it by
/// name, in file order.
pub(super) fn functions_reaching<'a>(
    index: &'a RustIndex,
    owner: &'a FunctionSummary,
) -> Vec<&'a FunctionSummary> {
    let mut reaching = vec![owner];
    let Some(file) = index.files().get(&owner.file) else {
        return reaching;
    };
    let functions: Vec<&FunctionSummary> = file
        .functions
        .iter()
        .filter(|function| function.source_role == FunctionSourceRole::Production)
        .collect();
    let mut definitions = BTreeMap::<&str, usize>::new();
    // Name to the functions whose body spells it, with whether the spelling
    // follows a `.` and whether it follows a `::`.
    let mut mentions = BTreeMap::<String, Vec<(usize, Mention)>>::new();
    for (at, function) in functions.iter().enumerate() {
        *definitions.entry(function.name.as_str()).or_default() += 1;
        for (name, mention) in names_in(&mask_comments_and_strings(&function.body)) {
            mentions.entry(name).or_default().push((at, mention));
        }
    }
    let mut seen: Vec<bool> = functions
        .iter()
        .map(|function| is_same_item(function, owner))
        .collect();
    let mut next = 0;
    while let Some(&callee) = reaching.get(next) {
        next += 1;
        if next > 1 && definitions.get(callee.name.as_str()) != Some(&1) {
            continue;
        }
        for &(at, mention) in mentions.get(&callee.name).into_iter().flatten() {
            if !seen[at] && mention.may_denote(callee) {
                seen[at] = true;
                reaching.push(functions[at]);
            }
        }
    }
    reaching
}

/// Whether the doc example `test` of the owner's file runs the owner:
/// `reaching` is [`functions_reaching`] of the same owner.
pub(super) fn doctest_runs_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    reaching: &[&FunctionSummary],
) -> bool {
    if test.file != owner.file {
        return false;
    }
    let documents_a_caller = index.files().get(&test.file).is_some_and(|file| {
        file.functions
            .iter()
            .filter(|function| {
                function.end_line > test.start_line
                    && test.name.contains(&format!(" - {} (line ", function.name))
            })
            .min_by_key(|function| function.end_line)
            .is_some_and(|documented| {
                reaching
                    .iter()
                    .any(|function| is_same_item(function, documented))
            })
    });
    documents_a_caller
        || index.doctest_source(test).is_some_and(|source| {
            names_in(&mask_comments_and_strings(source))
                .iter()
                .any(|(name, mention)| *name == owner.name && mention.may_denote(owner))
        })
}

fn is_same_item(left: &FunctionSummary, right: &FunctionSummary) -> bool {
    left.name == right.name
        && left.start_line == right.start_line
        && left.end_line == right.end_line
}

/// How a name is spelled where it occurs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mention {
    Bare,
    AfterDot,
    AfterPath,
}

impl Mention {
    fn may_denote(self, function: &FunctionSummary) -> bool {
        match function.item.container {
            FunctionContainer::Unknown => true,
            FunctionContainer::Free | FunctionContainer::Local => self != Self::AfterDot,
            FunctionContainer::Inherent { .. }
            | FunctionContainer::TraitImpl { .. }
            | FunctionContainer::Trait { .. } => self != Self::Bare,
        }
    }
}

/// The identifiers of masked code, each with its spelling. A name declared
/// here (`fn name`) is not a mention.
fn names_in(masked: &str) -> Vec<(String, Mention)> {
    let bytes = masked.as_bytes();
    let mut names = Vec::new();
    let mut at = 0;
    let mut declares = false;
    while at < bytes.len() {
        if !is_ident_byte(bytes[at]) {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && is_ident_byte(bytes[at]) {
            at += 1;
        }
        let Some(word) = masked.get(start..at) else {
            continue;
        };
        let before = masked.get(..start).unwrap_or_default().trim_end();
        let mention = if before.ends_with("::") {
            Mention::AfterPath
        } else if before.ends_with('.') && !before.ends_with("..") {
            Mention::AfterDot
        } else {
            Mention::Bare
        };
        if !std::mem::replace(&mut declares, word == "fn") {
            names.push((word.to_string(), mention));
        }
    }
    names
}
