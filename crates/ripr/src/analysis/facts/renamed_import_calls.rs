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
//! Resolving the path to the changed function stays with call identity: the
//! alias is rewritten to its own path, never to a bare name, so a path into
//! another module's same-named function stays another module's call.
//!
//! Only an alias that provably names one item is rewritten. A second import
//! or local item of the alias, a local binding of it anywhere in the test, a
//! block-scoped item that may bind it, a `cfg`-gated import, a leading `::`,
//! an unreadable path or a non-function-shaped original leaves the call
//! unchanged, so it keeps reading as it did before this pass.

use super::{OracleFact, RustIndex, SourceText, TestFact};
use crate::analysis::cancellation;
use crate::analysis::syntax::renamed_import::{
    Alias, rewrite_alias_calls, spells_a_bare_call_of, spells_a_renaming_import,
    unambiguous_aliases,
};

pub(super) fn normalize_renamed_import_calls(index: &mut RustIndex) -> Result<(), String> {
    let mut rewrites = Vec::new();
    for facts in index.files.values() {
        cancellation::checkpoint()?;
        if !spells_a_renaming_import(&facts.source) {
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
            let aliases = unambiguous_aliases(&scopes);
            if aliases.is_empty() {
                continue;
            }
            let body = rewrite_alias_calls(&test.body, &aliases);
            if body != test.body.as_str() {
                rewrites.push((id, body, aliases));
            }
        }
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
