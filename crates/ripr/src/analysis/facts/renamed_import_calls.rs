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

use super::{OracleFact, RustIndex, SourceText, TestFact};
use crate::analysis::cancellation;
use crate::analysis::classify::SpelledPathIdentities;
use crate::analysis::syntax::renamed_import::{
    Alias, RootReexports, rewrite_alias_calls, spells_a_bare_call_of, spells_a_renaming_import,
    test_aliases,
};
use std::path::Path;

mod root_reexports;

impl RustIndex {
    /// The root re-exports the tests of `file` are read with (#20212):
    /// `None` when `file` is no integration-test root or its `source` spells
    /// none of the names. The fact pass and the assertion-context read ask
    /// the same question here.
    pub(in crate::analysis) fn root_reexports_read_by(
        &self,
        file: &Path,
        source: &str,
    ) -> Option<&RootReexports> {
        self.root_reexports.as_ref().filter(|reexports| {
            reexports.may_be_named_in(source)
                && crate::analysis::classify::integration_test_root(self, file)
        })
    }
}

pub(super) fn normalize_renamed_import_calls(index: &mut RustIndex) -> Result<(), String> {
    let mut rewrites = Vec::new();
    let mut identities = SpelledPathIdentities::default();
    // #20212: `pub use price as cost;` in the root library, for a test's
    // plain `use demo::cost;`.
    index.root_reexports = index
        .root_library_name
        .as_ref()
        .zip(index.files.get(Path::new("src/lib.rs")))
        .map(|(crate_name, facts)| RootReexports {
            crate_name: crate_name.clone(),
            renames: root_reexports::root_reexport_renames(&facts.source),
        })
        .filter(|reexports| !reexports.renames.is_empty());
    for (file, facts) in &index.files {
        cancellation::checkpoint()?;
        let reexports = index.root_reexports_read_by(file, &facts.source);
        if reexports.is_none() && !spells_a_renaming_import(&facts.source) {
            continue;
        }
        for &id in &facts.tests {
            let test = &index.test_facts[id];
            if test.generated.is_some() || !test.body.contains('(') {
                continue;
            }
            let Some(scopes) = index
                .source_syntax
                .get(index, &test.file)
                .and_then(|snapshot| snapshot.name_scopes(test))
            else {
                continue;
            };
            let aliases = test_aliases(&scopes, reexports, &test.body);
            if aliases.is_empty() {
                continue;
            }
            let body = rewrite_alias_calls(&test.body, &aliases);
            if body == test.body.as_str() {
                continue;
            }
            let every_called_alias_settles = aliases
                .iter()
                .filter(|alias| spells_a_bare_call_of(&test.body, alias))
                .all(|alias| {
                    alias
                        .path
                        .split_last()
                        .is_some_and(|(name, module)| identities.settles(index, test, module, name))
                });
            if every_called_alias_settles {
                rewrites.push((id, body, aliases));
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
