//! #20317: an exact assertion whose actual side reads only part of the
//! owner's result, or rounds or clamps it, can pass on both versions.
//!
//! `expect(Math.round(tax(10))).toBe(2)` for `amount * 0.2` edited to
//! `amount * 0.21`, and `expect(greet("a b").split(" ")[0]).toBe("a")` for
//! `name + "!"` edited to `name + "?"`: the owner call returns another value
//! after the edit, and what the assertion reads of it is the same.
//!
//! Rule 18 (`ts_returned_expression_unexercised`) withdraws credit when the
//! owner call itself returns the same value on both versions, and refuses an
//! observed expression that holds any other call. This reader takes the next
//! step for those expressions: `literal_eval::projected_read` evaluates the
//! whole observed expression around the old and the new result.
//!
//! Withdraw-on-proof only. Credit is withdrawn when EVERY assertion of every
//! oracle-eligible related test is read, a weaker one beside the exact one
//! included, none of them sees the change, and at least one hides a changed
//! result behind its read. Any
//! assertion the evaluator cannot read keeps the finding as it was: a
//! non-literal argument, a regex, an optional chain, a shadowed owner, or a
//! test file that may bind or replace the `Math` or `parseInt` it reads.
//!
//! The assertions read here must also hold every mention of the owner's name
//! in the workspace, its declaration, exports and imports aside. A helper of
//! the test file (`const chk = (a, b) => expect(f(a)).toBe(b)`), a hook, a
//! callback argument, a thrown check or another source that calls the owner
//! can notice the edit without an assertion this reader sees.
//!
//! A bare local is read through its initializer
//! (`const cents = Math.round(tax(10)); expect(cents).toBe(2)`) under the
//! conditions the one-hop owner-call reading uses: one declaration, never
//! rewritten or handed to another call, and bound in the assertion's scope.

use std::collections::HashMap;

use super::super::returned_literal_pin_guard::{
    import_lines, no_other_source_names_owner, owner_named_once_in_code, quotes_the_name,
    snapshot_text,
};
use super::{
    Path, PathBuf, TsAliasMap, TypeScriptAssertion, TypeScriptOwner, TypeScriptRelatedCandidate,
    TypeScriptTest, changed_return_expressions, declaration_scope_binds,
    innermost_scope_containing, is_ident_byte, literal_eval,
    local_identifier_declared_in_test_body, observed_without_comments, scan_body_lexical_facts,
    single_local_initializer, ts_mask_literals_and_comments, ts_test_local_is_mutated,
    unshadowed_owner_namespace_receivers, word_occurrences,
};

/// Globals the projection reader folds; a test file that binds, replaces or
/// hands on one of these may read something else.
const FOLDED_GLOBALS: [&str; 2] = ["Math", "parseInt"];

/// Whether every related assertion reads the changed `return` through
/// an expression that evaluates to the same value before and after the edit.
#[allow(
    clippy::too_many_arguments,
    reason = "the same structurally distinct finding inputs rule 18 takes"
)]
pub(super) fn ts_projected_read_hides_change(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: Option<&HashMap<PathBuf, String>>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    other_credit_present: bool,
) -> bool {
    if other_credit_present {
        return false;
    }
    let Some((old_expression, new_expression)) =
        changed_return_expressions(line, line_text, old_line_text, owner, workspace_root)
    else {
        return false;
    };
    // The returned expression is read with the built-in `String`, `JSON`
    // and `Math`; rule 18 checks the first two against the owner's file
    // only when it folds them, so an expression that names any is left to
    // rule 18.
    let globals = ["String", "JSON", "Math"];
    let names_global = |text: &str| {
        // A long returned expression is masked only when it may name one.
        globals.iter().any(|global| text.contains(global))
            && ts_mask_literals_and_comments(text)
                .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .any(|token| globals.contains(&token))
    };
    if names_global(&old_expression) || names_global(&new_expression) {
        return false;
    }
    let mut hidden = false;
    let mut read_files: Vec<ReadFile<'_>> = Vec::new();
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let body = &candidate.test.body_text;
        if local_identifier_declared_in_test_body(body, &owner.name)
            || FOLDED_GLOBALS
                .iter()
                .any(|global| local_identifier_declared_in_test_body(body, global))
            || candidate
                .test
                .imports_in_file
                .iter()
                .any(|import| FOLDED_GLOBALS.contains(&import.local.as_str()))
        {
            return false;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
        let at = read_files
            .iter()
            .position(|file| file.test.file == candidate.test.file)
            .unwrap_or_else(|| {
                read_files.push(ReadFile {
                    test: candidate.test,
                    texts: Vec::new(),
                });
                read_files.len() - 1
            });
        let Some(read_file) = read_files.get_mut(at) else {
            return false;
        };
        for assertion in &candidate.test.assertions {
            // A weaker assertion beside the exact one can fail on one version
            // alone (`expect(f(10)).toBeLessThan(2.05)`), so it is read too.
            let Some(observed) = assertion.observed_expression.as_deref() else {
                return false;
            };
            // An expected side that calls the owner moves with the edit.
            let names_owner = |text: &Option<String>| {
                text.as_deref()
                    .map(ts_mask_literals_and_comments)
                    .is_some_and(|text| !identifier_offsets(&text, &owner.name).is_empty())
            };
            if names_owner(&assertion.expected_value_or_variant)
                || names_owner(&assertion.dynamic_expected_text)
                || assertion.has_dynamic_matcher_arg
            {
                return false;
            }
            let local = observed_local_initializer(candidate.test, assertion);
            let (observed, place) = match &local {
                Some((initializer, name_start)) => (
                    initializer.as_str(),
                    ReadPlace::Local(candidate.test.line, *name_start),
                ),
                None => (
                    observed,
                    assertion
                        .observed_start
                        .map_or(ReadPlace::Line(assertion.line), ReadPlace::Offset),
                ),
            };
            // One place can be read for several rows of a table, or by several
            // assertions on one local.
            if !read_file.texts.iter().any(|(seen, _)| *seen == place) {
                let mentions =
                    word_occurrences(&ts_mask_literals_and_comments(observed), &owner.name);
                read_file.texts.push((place, mentions));
            }
            // The global the read folds is the built-in one only when nothing
            // in the test file declares, replaces or hands it on.
            let masked = ts_mask_literals_and_comments(observed);
            let folded = FOLDED_GLOBALS
                .iter()
                .filter(|global| !identifier_offsets(&masked, global).is_empty());
            for global in folded {
                if !test_file_only_reads_global(candidate.test, workspace_root, global) {
                    return false;
                }
            }
            let read = literal_eval::projected_read(
                &owner.file,
                &literal_eval::OwnerReturn {
                    name: &owner.name,
                    receivers: &receivers,
                    params: &owner.params,
                    old_expression: &old_expression,
                    new_expression: &new_expression,
                },
                observed,
            );
            match read {
                Some(literal_eval::ProjectedRead::Hidden) => hidden = true,
                Some(literal_eval::ProjectedRead::Same) => {}
                Some(literal_eval::ProjectedRead::Seen) | None => return false,
            }
        }
    }
    hidden && every_mention_is_read(owner, &read_files, sources, workspace_root)
}

/// Where a read text stands: the observed argument of an assertion by its
/// offset in the file, or by its line when a table row was substituted into
/// it, and a local's initializer by its test and the offset of its name.
#[derive(PartialEq)]
enum ReadPlace {
    Offset(u32),
    Line(usize),
    Local(usize, usize),
}

/// One test file, and how often each text read in it names the owner.
struct ReadFile<'a> {
    test: &'a TypeScriptTest,
    texts: Vec<(ReadPlace, usize)>,
}

/// Whether every mention of the owner's name in the workspace, its
/// declaration, exports and imports aside, stands in a text read above.
/// Sources that were not all read, a default export and a file that cannot
/// be read give `false`, which keeps the credit.
fn every_mention_is_read(
    owner: &TypeScriptOwner,
    read_files: &[ReadFile<'_>],
    sources: Option<&HashMap<PathBuf, String>>,
    workspace_root: Option<&Path>,
) -> bool {
    let (Some(root), Some(sources)) = (workspace_root, sources) else {
        return false;
    };
    let Some(module) = snapshot_text(root, &owner.file) else {
        return false;
    };
    // A default export can be imported under any name.
    if module.contains("export default")
        || module.contains("export =")
        || module.contains(&format!("module.exports = {}", owner.name))
        || quotes_the_name(&module, &owner.name)
        || !owner_named_once_in_code(owner, &module)
    {
        return false;
    }
    read_files.iter().all(|file| {
        let Some(source) = snapshot_text(root, &file.test.file) else {
            return false;
        };
        let masked = ts_mask_literals_and_comments(&source);
        let names = [owner.name.as_str()];
        let Some(imports) = import_lines(&source, &masked, file.test, &owner.name, &names) else {
            return false;
        };
        let mentions: usize = masked
            .lines()
            .zip(&imports)
            .filter(|(_, import)| !**import)
            .map(|(line, _)| word_occurrences(line, &owner.name))
            .sum();
        let read: usize = file.texts.iter().map(|(_, mentions)| mentions).sum();
        mentions == read && !quotes_the_name(&source, &owner.name)
    }) && no_other_source_names_owner(
        owner,
        read_files.iter().map(|file| file.test.file.as_path()),
        sources,
    ) && !super::super::discovery::workspace_may_hold_component_sources(root)
}

/// Whether every use of the global `name` in the test file is a plain call of
/// it (`parseInt(..)`) or a read of one of its members (`Math.round(..)`).
///
/// A declaration (`const Math = ..`, `function parseInt(..)`), an assignment
/// (`Math.round = ..`), a hand-over (`vi.spyOn(Math, "round")`, `const M =
/// Math`) and a quoted name (`vi.stubGlobal("Math", ..)`) are all something
/// else. A file that cannot be read gives `false`, which keeps the credit.
fn test_file_only_reads_global(
    test: &TypeScriptTest,
    workspace_root: Option<&Path>,
    name: &str,
) -> bool {
    let Some(text) = workspace_root
        .and_then(|root| {
            crate::analysis::committed_source::read_source_bytes(root, &test.file)
                .ok()
                .flatten()
        })
        .and_then(super::super::decode_source_bytes)
    else {
        return false;
    };
    source_only_reads_global(&text, name)
}

pub(super) fn source_only_reads_global(text: &str, name: &str) -> bool {
    if ['"', '\'', '`']
        .iter()
        .any(|quote| text.contains(&format!("{quote}{name}{quote}")))
    {
        return false;
    }
    let masked = ts_mask_literals_and_comments(text);
    identifier_offsets(&masked, name).into_iter().all(|start| {
        let before = masked[..start].trim_end();
        let rest = masked[start + name.len()..].trim_start();
        if before.ends_with("function") {
            return false;
        }
        if rest.starts_with('(') {
            // A method head (`parseInt(s) { .. }`) binds no variable.
            return true;
        }
        let Some(member) = rest.strip_prefix('.') else {
            return false;
        };
        // `Set.prototype.add = ..` is a write; `Array.prototype.slice.call(..)`
        // is none, but nothing tells it from the call of a patched method.
        if member.trim_start().starts_with("prototype") {
            return false;
        }
        let after = member
            .trim_start()
            .trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$'))
            .trim_start();
        // `Math.round(..)`, or `Math.PI` in an expression; never a write.
        after.starts_with('(')
            || after.starts_with("==")
            || !(before.ends_with("++")
                || before.ends_with("--")
                || before.ends_with("delete")
                || after.starts_with("++")
                || after.starts_with("--")
                || after
                    .trim_start_matches(['+', '-', '*', '/', '%', '&', '|', '^', '<', '>', '?'])
                    .starts_with('='))
    })
}

/// The byte offsets of `name` in `code` as a whole identifier.
pub(super) fn identifier_offsets(code: &str, name: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    code.match_indices(name)
        .map(|(start, _)| start)
        .filter(|&start| {
            let end = start + name.len();
            (start == 0 || !is_ident_byte(bytes[start - 1]))
                && bytes.get(end).is_none_or(|&byte| !is_ident_byte(byte))
        })
        .collect()
}

/// The initializer of the bare local the assertion observes and the offset of
/// the local's name in the test body, when the local
/// is declared once, never rewritten or escaped, and bound where the
/// assertion reads it. `None` for any other observed expression.
fn observed_local_initializer(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
) -> Option<(String, usize)> {
    let ident = assertion.observed_expression.as_deref()?.trim();
    let bytes = ident.as_bytes();
    let bare = bytes
        .first()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$'))
        && bytes.iter().all(|&byte| is_ident_byte(byte));
    if !bare {
        return None;
    }
    let scan = scan_body_lexical_facts(test.body_text.as_str(), ident);
    let init = single_local_initializer(test, ident)?;
    if ts_test_local_is_mutated(test, ident) {
        return None;
    }
    let observed_at = only_use_on_assertion_line(test, assertion, ident, init.name_start)?;
    let scope = innermost_scope_containing(&scan.scopes, init.name_start);
    if !declaration_scope_binds(scope, observed_at) {
        return None;
    }
    let initializer = observed_without_comments(&init.initializer);
    let initializer = initializer.trim();
    Some((
        initializer
            .strip_prefix("await ")
            .map_or(initializer, str::trim)
            .to_string(),
        init.name_start,
    ))
}

/// Where the assertion's own line reads `ident`, its declaration aside.
/// `None` unless the line reads it exactly once.
fn only_use_on_assertion_line(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    ident: &str,
    declared_at: usize,
) -> Option<usize> {
    let body = test.body_text.as_str();
    let code = ts_mask_literals_and_comments(body);
    if code.len() != body.len() {
        return None;
    }
    let line = assertion.line.checked_sub(test.line)?;
    let start: usize = body.split_inclusive('\n').take(line).map(str::len).sum();
    let end = start + body.split('\n').nth(line)?.len();
    let mut uses = identifier_offsets(code.get(start..end)?, ident)
        .into_iter()
        .map(|at| start + at)
        .filter(|&at| at != declared_at);
    let only = uses.next()?;
    uses.next().is_none().then_some(only)
}
