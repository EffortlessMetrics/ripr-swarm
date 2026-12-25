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
//! A bare local is read through its initializer
//! (`const cents = Math.round(tax(10)); expect(cents).toBe(2)`) under the
//! conditions the one-hop owner-call reading uses: one declaration, never
//! rewritten or handed to another call, and bound in the assertion's scope.

use super::{
    Path, TsAliasMap, TypeScriptAssertion, TypeScriptOwner, TypeScriptRelatedCandidate,
    TypeScriptTest, changed_return_expressions, declaration_scope_binds,
    innermost_scope_containing, is_ident_byte, literal_eval,
    local_identifier_declared_in_test_body, observed_without_comments, scan_body_lexical_facts,
    single_local_initializer, ts_mask_literals_and_comments, ts_test_local_is_mutated,
    unshadowed_owner_namespace_receivers,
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
    let names_global = |text: &str| {
        ts_mask_literals_and_comments(text)
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .any(|token| matches!(token, "String" | "JSON" | "Math"))
    };
    if names_global(&old_expression) || names_global(&new_expression) {
        return false;
    }
    let mut hidden = false;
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
            let observed = local.as_deref().unwrap_or(observed);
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
    hidden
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

/// Ways to replace a global without writing `name = ..`.
const GLOBAL_WRITERS: [&str; 13] = [
    "assign",
    "defineProperties",
    "defineProperty",
    "global",
    "globalThis",
    "replaceProperty",
    "self",
    "setSystemTime",
    "spyOn",
    "stub",
    "stubGlobal",
    "useFakeTimers",
    "window",
];

pub(super) fn source_only_reads_global(text: &str, name: &str) -> bool {
    let masked = ts_mask_literals_and_comments(text);
    let writes = GLOBAL_WRITERS
        .iter()
        .any(|writer| !identifier_offsets(&masked, writer).is_empty());
    // `vi.stubGlobal("Date", ..)`; `getType(x) === "Date"` only spells it.
    if writes
        && ['"', '\'', '`']
            .iter()
            .any(|quote| text.contains(&format!("{quote}{name}{quote}")))
    {
        return false;
    }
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
        // `new Date`, `x instanceof Date`, `expect(isType(x, Date))`.
        if rest.starts_with([',', ')', ';']) && !writes && in_an_expect(before) {
            return true;
        }
        let Some(mut member) = rest.strip_prefix('.') else {
            return false;
        };
        // `Array.prototype.at = ..` writes as `Math.round = ..` does.
        let after = loop {
            let after = member
                .trim_start()
                .trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$'))
                .trim_start();
            match after.strip_prefix('.') {
                Some(next) => member = next,
                None => break after,
            }
        };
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

/// Whether the statement that `before` ends in asserts: `expect(isType(x,`.
fn in_an_expect(before: &str) -> bool {
    let statement = before
        .rfind([';', '{', '}', '\n'])
        .map_or(before, |end| before.get(end + 1..).unwrap_or_default());
    statement.trim_start().starts_with("expect(")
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

/// The initializer of the bare local the assertion observes, when the local
/// is declared once, never rewritten or escaped, and bound where the
/// assertion reads it. `None` for any other observed expression.
fn observed_local_initializer(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
) -> Option<String> {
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
    Some(
        initializer
            .strip_prefix("await ")
            .map_or(initializer, str::trim)
            .to_string(),
    )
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
