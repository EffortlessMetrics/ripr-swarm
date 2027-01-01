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
//! A run that extends its index starts again from the parsed facts
//! (#21723), so every test is judged once against the merged file set.
//! Nothing written is stored in the on-disk fact cache, so each process
//! judges from the source.

use super::{OracleFact, RustIndex, SourceText, TestFact};
use crate::analysis::cancellation;
use crate::analysis::classify::SpelledPathIdentities;
use crate::analysis::process_text_memo::{self, ProcessTextMemo, TextAnswers};
use crate::analysis::syntax::NameScopes;
use crate::analysis::syntax::renamed_import::{
    Alias, drop_aliases_macro_input_may_bind, rewrite_alias_calls, spells_a_bare_call_of,
    spells_a_renaming_import, unambiguous_aliases,
};
use std::sync::{Arc, LazyLock};

pub(super) fn normalize_renamed_import_calls(index: &mut RustIndex) -> Result<(), String> {
    normalize_renamed_import_calls_through(index, scope_memo())
}

fn normalize_renamed_import_calls_through(
    index: &mut RustIndex,
    memo: Option<&ScopeMemo>,
) -> Result<(), String> {
    let mut rewrites = Vec::new();
    let mut identities = SpelledPathIdentities::default();
    let mut renaming = Vec::new();
    for facts in index.files.values() {
        cancellation::checkpoint()?;
        if spells_a_renaming_import(&facts.source) {
            renaming.push(facts);
        }
    }
    // Without a memo the files may be read ahead, on the pool (#21685).
    let mut ahead = match memo {
        None => read_scopes_ahead(index, &renaming)?,
        Some(_) => Vec::new(),
    };
    ahead.resize_with(renaming.len(), Vec::new);
    for (facts, mut ahead) in renaming.into_iter().zip(ahead) {
        cancellation::checkpoint()?;
        let mut kept = KeptScopes::of(memo, &facts.source);
        ahead.resize_with(facts.tests.len(), || None);
        for (&id, ahead) in facts.tests.iter().zip(ahead) {
            let test = &index.test_facts[id];
            if !reads_scopes(test) {
                continue;
            }
            let scopes = match ahead {
                Some(scopes) => {
                    #[cfg(test)]
                    READ_AHEAD_ANSWERS.with(|answers| answers.set(answers.get() + 1));
                    scopes
                }
                None => kept.name_scopes(test, || read_scopes(index, test)),
            };
            let Some(scopes) = scopes else {
                continue;
            };
            let mut aliases = unambiguous_aliases(&scopes);
            drop_aliases_macro_input_may_bind(&mut aliases, &test.body);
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

/// Whether the pass reads the name scopes around `test`.
fn reads_scopes(test: &TestFact) -> bool {
    test.generated.is_none() && test.body.contains('(')
}

/// The name scopes around `test`, read from its file's source snapshot.
fn read_scopes(index: &RustIndex, test: &TestFact) -> Option<Arc<NameScopes>> {
    index
        .source_syntax
        .get(index, &test.file)
        .and_then(|snapshot| snapshot.name_scopes(test))
}

/// One file's answers, in the order of its tests: `None` for a test the
/// pass does not read.
type FileScopes = Vec<Option<KeptAnswer>>;

/// #21685: read the scopes of every file's tests on the pool.
///
/// The first question to a file's source snapshot parses the file. A
/// one-shot command holds no memo of the answers, so on a large workspace
/// the pass parsed every test file that renames an import one after
/// another. Each answer is the one `read_scopes` gives the pass, from the
/// same snapshot; the answers are handed over rather than left in the
/// snapshot memo, which keeps only a few megabytes of files. One file, a
/// caller already on a pool worker, or a pool that cannot be built reads in
/// the pass as before.
fn read_scopes_ahead(
    index: &RustIndex,
    renaming: &[&super::index::IndexedFileFacts],
) -> Result<Vec<FileScopes>, String> {
    use rayon::prelude::*;

    if renaming.len() < 2 || rayon::current_thread_index().is_some() {
        return Ok(Vec::new());
    }
    #[cfg(test)]
    if READ_AHEAD_OFF.with(std::cell::Cell::get) {
        return Ok(Vec::new());
    }
    // The read recurses over the file's macros and nesting, and the pass ran
    // on the analysis thread's stack: the workers get the same, not the
    // 2 MiB default of the global pool's.
    let Ok(pool) = rayon::ThreadPoolBuilder::new()
        .stack_size(READ_AHEAD_STACK_BYTES)
        .thread_name(|worker| format!("ripr-renamed-imports-{worker}"))
        .build()
    else {
        return Ok(Vec::new());
    };
    #[cfg(test)]
    READ_AHEAD_FILES.with(|files| files.set(files.get() + renaming.len()));
    let token = cancellation::current_token();
    pool.install(|| {
        renaming
            .par_iter()
            .map(|facts| {
                cancellation::with_optional_token(token.as_ref(), || {
                    facts
                        .tests
                        .iter()
                        .map(|&id| {
                            cancellation::checkpoint()?;
                            let test = &index.test_facts[id];
                            Ok(reads_scopes(test).then(|| read_scopes(index, test)))
                        })
                        .collect()
                })
            })
            .collect()
    })
}

/// Stack of a read-ahead worker; matches the `--budget` analysis thread and
/// the classify workers.
const READ_AHEAD_STACK_BYTES: usize = 16 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    /// Files handed to the pool by `read_scopes_ahead` on this thread.
    static READ_AHEAD_FILES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Answers the pass took from `read_scopes_ahead` on this thread.
    static READ_AHEAD_ANSWERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Set by a test that wants the pass to read every file itself.
    static READ_AHEAD_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

type ScopeKey = (String, usize, usize);
type KeptAnswer = Option<Arc<NameScopes>>;
type ScopeMemo = ProcessTextMemo<ScopeKey, KeptAnswer>;

/// The name-scope memo of a long-lived server; `None` in one-shot commands.
fn scope_memo() -> Option<&'static ScopeMemo> {
    static MEMO: LazyLock<ScopeMemo> = LazyLock::new(ProcessTextMemo::default);
    process_text_memo::enabled(&MEMO)
}

/// The name scopes around one file's tests, kept between index builds by a
/// long-lived server (#13754). The scopes around a test are a pure reading
/// of the file's text (the text the source snapshot parses) and of the
/// test's name and lines, so a save no longer parses every unchanged file
/// that renames an import in both of its index builds. The file's text is
/// looked up once, on the first test that asks, and not once per test.
struct KeptScopes<'a> {
    memo: Option<&'a ScopeMemo>,
    source: &'a str,
    /// Unset until the first test asks; then the file text's entry, or
    /// `None` when the text cannot be remembered.
    text: Option<Option<TextAnswers<ScopeKey, KeptAnswer>>>,
}

impl<'a> KeptScopes<'a> {
    fn of(memo: Option<&'a ScopeMemo>, source: &'a str) -> Self {
        Self {
            memo,
            source,
            text: None,
        }
    }

    /// `read`'s answer for `test`, from the memo when there is one. A
    /// generated test is not in the key, so it always reads.
    fn name_scopes(
        &mut self,
        test: &TestFact,
        read: impl FnOnce() -> Option<Arc<NameScopes>>,
    ) -> Option<Arc<NameScopes>> {
        let Some(memo) = self.memo.filter(|_| test.generated.is_none()) else {
            return read();
        };
        let source = self.source;
        let Some(text) = self.text.get_or_insert_with(|| memo.text(source)) else {
            return read();
        };
        memo.answer_in(
            text,
            &(test.name.clone(), test.start_line, test.end_line),
            |scopes| scopes.as_deref().map_or(1, scopes_weight),
            read,
        )
    }
}

/// A cheap size for the byte limit. Function-body scopes belong to one
/// test and are counted by their entries; module scopes are shared between
/// a file's tests and count as a pointer each.
fn scopes_weight(scopes: &NameScopes) -> usize {
    scopes
        .scopes
        .iter()
        .map(|scope| {
            if !scope.fn_body {
                return 16;
            }
            64 + 48
                * (scope.local_bindings.len()
                    + scope.imports.len()
                    + scope.globs.len()
                    + scope.defines.len())
        })
        .sum()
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
