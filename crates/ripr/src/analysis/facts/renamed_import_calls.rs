//! #14558: a call through a renaming import is the call of the imported
//! function.
//!
//! A test that writes `use crate::pricing::owner as dt;` and then `dt(100)`
//! runs `crate::pricing::owner(100)`. Call facts are built per body without
//! the file's `use` scope, so the call is first named `dt` and no consumer
//! of the call name can tell it from an unrelated function. This pass reads
//! the test's own scope once, after the test roles are settled, and writes
//! each call of an unambiguous alias as the path-qualified call it stands
//! for. Every later reader (related-test selection, call identity,
//! activation, oracle reading) then sees the call it would see if the test
//! had spelled the path, and can credit no more than that spelling would.
//!
//! A call is rewritten only when its path settles on one indexed function
//! (`classify::SpelledPathIdentities`, the call-identity reading of a
//! spelled path): the path names that function's module from its own crate
//! and no unplaced same-named definition competes. A path call identity
//! cannot place (a re-export module, a dependency, an unindexed module, a
//! flat bin root's sibling file) is left alone, because an unsettled spelled
//! path keeps name-keyed credit and the alias must not gain it. The alias is
//! rewritten to its own path, never to a bare name, so a path into another
//! module's same-named function stays another module's call.
//!
//! Only an alias that provably names one item is rewritten. A second import
//! or local item of the alias, a local binding of it anywhere in the test, a
//! block-scoped item that may bind it, a macro input that may bind it, a
//! `cfg`-gated import, a leading `::`,
//! an unreadable path or a non-function-shaped original leaves the call
//! unchanged, so it keeps reading as it did before this pass. A test is
//! rewritten whole or not at all: when any alias it calls does not settle,
//! every call in it keeps its spelling, so the assertion-context reader
//! (`syntax/owner_pin.rs`) matches one of the two texts it fingerprints.
//!
//! A test already written is not judged again: when one run extends its
//! index in place, a test written under the earlier file set stays written.
//! Nothing written is stored in the on-disk fact cache, so each process
//! judges from the source.

use super::index::{FactId, IndexedFileFacts};
use super::{OracleFact, RustIndex, SourceText, TestFact};
use crate::analysis::cancellation;
use crate::analysis::classify::SpelledPathIdentities;
use crate::analysis::syntax::renamed_import::{
    Alias, drop_aliases_macro_input_may_bind, may_call_by_name, names_after_as,
    rewrite_alias_calls, spells_a_bare_call_of, spells_a_renaming_import, unambiguous_aliases,
};
use std::path::Path;

/// One test whose body an alias rewrite would change, before it is known
/// whether every alias it calls settles.
struct Candidate {
    id: FactId<TestFact>,
    body: String,
    aliases: Vec<Alias>,
}

pub(super) fn normalize_renamed_import_calls(index: &mut RustIndex) -> Result<(), String> {
    use rayon::prelude::*;
    let mut rewrites = Vec::new();
    let mut identities = SpelledPathIdentities::default();
    // Reading one file's scopes parses the file and depends on no other file,
    // so it runs on the rayon pool; the indexed collect keeps file order, and
    // the settling below asks in the order of the serial walk.
    let token = cancellation::current_token();
    let files: Vec<_> = index.files.iter().collect();
    let shared: &RustIndex = index;
    let per_file: Vec<Result<Vec<Candidate>, String>> = files
        .par_iter()
        .map(|(path, facts)| {
            cancellation::with_optional_token(token.as_ref(), || {
                cancellation::checkpoint()?;
                Ok(file_candidates(shared, path, facts))
            })
        })
        .collect();
    for candidates in per_file {
        cancellation::checkpoint()?;
        for candidate in candidates? {
            let test = &index.test_facts[candidate.id];
            let every_called_alias_settles = candidate
                .aliases
                .iter()
                .filter(|alias| spells_a_bare_call_of(&test.body, alias))
                .all(|alias| {
                    alias
                        .path
                        .split_last()
                        .is_some_and(|(name, module)| identities.settles(index, test, module, name))
                });
            if every_called_alias_settles {
                rewrites.push((candidate.id, candidate.body, candidate.aliases));
            }
        }
    }
    if !identities.is_empty() {
        // The identities read the index mid-build; no memo they filled may
        // answer for the finished index.
        index.call_identity_memos.clear();
    }
    for (id, body, aliases) in rewrites {
        let test = &mut index.test_facts[id];
        test.body = SourceText::owned(body);
        rewrite_facts(test, &aliases);
    }
    Ok(())
}

/// The tests of one file whose bodies call an unambiguous renaming import.
/// Most files with such an import call none of their aliases in a test, which
/// the text alone shows, so only the others are parsed for their scopes.
fn file_candidates(index: &RustIndex, path: &Path, facts: &IndexedFileFacts) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    if facts.tests.is_empty() || !spells_a_renaming_import(&facts.source) {
        return candidates;
    }
    let names = names_after_as(&facts.source);
    for &id in &facts.tests {
        let test = &index.test_facts[id];
        if test.generated.is_some() || !test.body.contains('(') {
            continue;
        }
        // The names are those of this file's text, so they answer only for a
        // test whose scopes are read from the same file.
        if test.file == path
            && names
                .as_ref()
                .is_some_and(|names| !names.iter().any(|name| may_call_by_name(&test.body, name)))
        {
            continue;
        }
        let Some(scopes) = index
            .source_syntax
            .get(index, &test.file)
            .and_then(|snapshot| snapshot.name_scopes(test))
        else {
            continue;
        };
        let mut aliases = unambiguous_aliases(&scopes);
        drop_aliases_macro_input_may_bind(&mut aliases, &test.body);
        if aliases.is_empty() {
            continue;
        }
        let body = rewrite_alias_calls(&test.body, &aliases);
        if body != test.body.as_str() {
            candidates.push(Candidate { id, body, aliases });
        }
    }
    candidates
}

/// Carry the body rewrite to the facts built from the same text: call
/// names and lines, and the assertion text a reader quotes.
fn rewrite_facts(test: &mut TestFact, aliases: &[Alias]) {
    for call in &mut test.calls {
        // A call fact is `(line, name)`; its text is the whole line. It is
        // the alias's call only when that line holds a bare `alias(..)` the
        // body rewrite changed. `x.alias(..)`, `m::alias(..)`, `fn alias(`
        // and a macro name stay what they were.
        if let Some(alias) = aliases
            .iter()
            .find(|alias| alias.bound == call.name && spells_a_bare_call_of(&call.text, alias))
            && let Some(original) = alias.path.last()
        {
            call.name = original.clone();
        }
        let text = rewrite_alias_calls(&call.text, aliases);
        if text != call.text.as_str() {
            call.text = text.into();
        }
    }
    let calls = test.calls.make_mut();
    calls.sort_by(|a, b| a.line.cmp(&b.line).then(a.name.cmp(&b.name)));
    calls.dedup_by(|a, b| a.line == b.line && a.name == b.name);
    for assertion in &mut test.assertions {
        rewrite_assertion(assertion, aliases);
    }
}

fn rewrite_assertion(assertion: &mut OracleFact, aliases: &[Alias]) {
    assertion.text = rewrite_alias_calls(&assertion.text, aliases);
    for token in &mut assertion.observed_tokens {
        *token = rewrite_alias_calls(token, aliases);
    }
}

#[cfg(test)]
mod tests;
