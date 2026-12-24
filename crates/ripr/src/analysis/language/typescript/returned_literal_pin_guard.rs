//! A `return <expression>` replaced by a literal every related assertion
//! already expects (#18936).
//!
//! `return !!protocol && SCRIPT_RE.test(protocol);` edited to `return true;`
//! makes the owner yield `true` wherever that statement runs. When every
//! assertion the related tests make on the owner is an exact check that a
//! whole owner call equals `true`, each of them expects the value the edited
//! statement now yields for every input: an assertion that held before the
//! edit holds after it, whichever return its call takes, so none of them
//! tells the two versions apart.
//!
//! The rule only withdraws credit, and only on proof. The changed line must
//! be a one-line `return <scalar literal>` of the owner's own function level
//! that replaced a one-line `return` of a non-literal expression; the owner
//! must be a plain function named once in its module (no recursion, alias or
//! re-export that could feed the result back through another expression);
//! every oracle-eligible related test must call the owner itself (directly
//! or through a barrel that re-exports it under its own name), sit in a
//! file the diff leaves untouched, and hold nothing but exact whole-call
//! assertions expecting that literal; and the code of those files must name
//! the owner nowhere else but its import. A weaker assertion, a negated or
//! dynamic expected side, a member or wrapper of the result, a spy on a call
//! the old expression made, or an assertion expecting any other value keeps
//! the existing verdict.
//!
//! The reading is conditional on the related tests holding before the edit.
//! A test that failed on the old expression and passes on the literal does
//! tell the versions apart; an untouched test file is the static stand-in
//! for "held before" (the assumption RIPR-SPEC-0238 and RIPR-SPEC-0243 rule
//! 20 already make), and the finding wording states the condition. Where
//! the old expression read no parameter the condition is known to fail (a
//! constant that differs from the literal gave every call another value),
//! so the rule applies only to an old expression that reads a parameter.

use super::literal_arm_return_guard::{owner_returns, returned_literal_text, scalar_constant};
use super::*;

/// The changed return: the literal it yields after the edit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReturnedLiteralPin {
    pub(crate) new_value: ArmConstant,
    /// The literal as written on the head side (`true`, `'guest'`).
    pub(crate) new_text: String,
}

/// `Some` when the changed line `line` is a one-line `return <scalar
/// literal>` at the function level of a plain function or arrow owner, and
/// the line it replaced was a one-line `return` of an expression that is not
/// a scalar literal and reads one of the owner's parameters.
pub(crate) fn returned_literal_pin(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<ReturnedLiteralPin> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let new_text = returned_literal_text(line_text)?;
    let new_value = scalar_constant(new_text)?;
    // `undefined` is also what a bare `return;` or a fall-through yields, and
    // an ordinary identifier a scope may rebind.
    if new_value == ArmConstant::Undefined {
        return None;
    }
    // A literal replaced by a literal is the #15306 arm reading's subject.
    let old_text = returned_literal_text(old_line_text?)?;
    if scalar_constant(old_text).is_some() {
        return None;
    }
    // The replaced expression must read one of the owner's parameters. A
    // constant (`return NaN;` to `return 0;`) gave every call another value,
    // so an assertion expecting the new literal failed before the edit and
    // does tell the versions apart.
    let masked_old = ts_mask_literals_and_comments(old_text);
    if !owner
        .params
        .iter()
        .any(|param| super::classifier::word_occurrences(&masked_old, param) > 0)
    {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let changed = line.checked_sub(owner.source_start_line())?;
    if source.lines().nth(changed).map(str::trim) != Some(line_text.trim()) {
        return None;
    }
    // The return must be the owner's own: a nested callback's `return true`
    // is that callback's result, and a generator or concise arrow is refused.
    let (returns, _) = owner_returns(&owner.file, source)?;
    let mut on_line = returns.iter().filter(|(at, _)| *at == changed);
    let (_, value) = on_line.next()?;
    if on_line.next().is_some() || value.as_ref() != Some(&new_value) {
        return None;
    }
    Some(ReturnedLiteralPin {
        new_value,
        new_text: new_text.to_string(),
    })
}

/// `true` when every assertion the related tests make on the owner expects
/// exactly the literal the changed return now yields, so none of them can
/// tell the edit from the expression it replaced. Anything this reader
/// cannot prove keeps the existing verdict (`false`).
pub(crate) fn ts_returned_literal_already_expected(
    change: &ReturnedLiteralPin,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    changed_paths: &[PathBuf],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    // A second mention of the owner in its module may be a recursive call,
    // an alias or a wrapper that feeds the changed result through another
    // expression (`!isOdd(n - 1)`), where an assertion expecting the literal
    // can still tell the versions apart.
    if !workspace_root.is_some_and(|root| owner_named_once_in_code(owner, root)) {
        return false;
    }
    // A test of an exported wrapper is not a related test once another test
    // calls the owner itself, yet it may expect a result the edit changes.
    if a_test_names_an_entry(owner, all_tests) {
        return false;
    }
    let mut accounted: Vec<AccountedFile<'_>> = Vec::new();
    let mut expected_seen = false;
    for candidate in candidates.iter().filter(|c| c.relation.uses_oracle()) {
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
                // A barrel hop lands on the owner's own export: the test
                // still calls the owner itself. A renamed local is not one
                // of `names` below and keeps the verdict.
                | TypeScriptRelationKind::ReExportChainFollowed
        ) || local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name)
        {
            return false;
        }
        // A test the diff also touches may be new or re-expected: nothing
        // says it held on the old expression.
        let test_file = normalized_path(&candidate.test.file);
        if changed_paths
            .iter()
            .any(|changed| normalized_path(changed) == test_file)
        {
            return false;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let at = accounted
            .iter()
            .position(|file| file.test.file == candidate.test.file)
            .unwrap_or_else(|| {
                accounted.push(AccountedFile {
                    test: candidate.test,
                    names: Vec::new(),
                    checks: Vec::new(),
                });
                accounted.len() - 1
            });
        let Some(file) = accounted.get_mut(at) else {
            return false;
        };
        file.names.extend(names.iter().copied());
        for assertion in &candidate.test.assertions {
            // A truthiness or other weak check may still separate the literal
            // from the old result (`toBeFalsy()` against `return true`).
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || assertion.oracle_kind != OracleKind::ExactValue
                || assertion.has_dynamic_matcher_arg
                || assertion.mock_payload.is_some()
                || assertion.error_payload.is_some()
            {
                return false;
            }
            if ts_observed_owner_call_arguments(
                candidate.test,
                assertion,
                &names,
                owner,
                &receivers,
            )
            .is_none()
            {
                return false;
            }
            let Some(expected) = assertion.expected_value_or_variant.as_deref() else {
                return false;
            };
            if !same_literal(expected, change) {
                return false;
            }
            file.checks.push(assertion);
            expected_seen = true;
        }
    }
    expected_seen
        && workspace_root.is_some_and(|root| {
            accounted
                .iter()
                .all(|file| owner_named_only_in_checks(file, owner, root))
        })
}

/// `true` when a test names an exported function, of any module, whose code
/// reaches the owner (`module_entries`), or when such an entry is a default
/// export, which a test may import under any name.
fn a_test_names_an_entry(owner: &TypeScriptOwner, all_tests: &[TypeScriptTest]) -> bool {
    owner.module_entries.iter().any(|entry| {
        entry.exported_as_default
            || all_tests.iter().any(|test| {
                super::classifier::word_occurrences(&test.body_text, &entry.name) > 0
                    || test.imports_in_file.iter().any(|import| {
                        import.imported.as_deref() == Some(entry.name.as_str())
                            && super::classifier::word_occurrences(&test.body_text, &import.local)
                                > 0
                    })
            })
    })
}

/// One test file and the assertions judged in it.
struct AccountedFile<'a> {
    test: &'a TypeScriptTest,
    /// Every local name the file's related tests call the owner by.
    names: Vec<&'a str>,
    checks: Vec<&'a TypeScriptAssertion>,
}

/// Words that let a check pass when its comparison fails, compare something
/// other than the plain result, or replace a matcher: a caught or expected
/// failure, a promise modifier (`.resolves` rejects a plain literal), a custom
/// matcher.
const UNREAD_CHECK_WORDS: [&str; 8] = [
    "try",
    "catch",
    "fails",
    "failing",
    "expectFailure",
    "resolves",
    "rejects",
    "extend",
];

/// `true` when the code of the test file names the owner only in its import
/// statements and once inside the observed argument of each judged assertion.
/// Any other mention (a hook, a helper, an alias, a callback argument, a
/// registration ripr does not read as a test, a nested call) may feed a check
/// this reader never judged. Mentions are matched by line, so two calls on
/// one line refuse. An unreadable file is `false`.
fn owner_named_only_in_checks(
    file: &AccountedFile<'_>,
    owner: &TypeScriptOwner,
    root: &Path,
) -> bool {
    let Some(source) = crate::analysis::committed_source::read_source_bytes(root, &file.test.file)
        .ok()
        .flatten()
        .and_then(super::decode_source_bytes)
        .map(super::bounded_read::normalize_crlf)
    else {
        return false;
    };
    let masked = ts_mask_literals_and_comments(&source);
    if masked.lines().count() != source.lines().count()
        || UNREAD_CHECK_WORDS
            .iter()
            .any(|word| super::classifier::word_occurrences(&masked, word) > 0)
    {
        return false;
    }
    let mut names = file.names.clone();
    names.sort_unstable();
    names.dedup();
    let Some(imports) = import_lines(&source, file.test, &owner.name, &names) else {
        return false;
    };
    // Owner mentions per code line, import lines left out.
    let mentions: Vec<usize> = masked
        .lines()
        .zip(&imports)
        .map(|(text, import)| {
            if *import {
                return 0;
            }
            names
                .iter()
                .map(|name| super::classifier::word_occurrences(text, name))
                .sum()
        })
        .collect();
    let text = SourceText::new(&source);
    // The lines each judged assertion's observed argument spans, 1-based.
    let mut regions: Vec<(usize, usize)> = file
        .checks
        .iter()
        .map(
            |check| match (check.observed_start, &check.observed_expression) {
                (Some(start), Some(observed)) => {
                    let start = start as usize;
                    (
                        text.line_for_offset(start),
                        text.line_for_offset(start + observed.len()),
                    )
                }
                // A substituted table row keeps its line, not its offset.
                _ => (check.line, check.line),
            },
        )
        .collect();
    regions.sort_unstable();
    regions.dedup();
    regions.windows(2).all(|pair| match pair {
        [(_, end), (start, _)] => end < start,
        _ => true,
    }) && regions.iter().all(|(start, end)| {
        start
            .checked_sub(1)
            .and_then(|from| mentions.get(from..*end))
            .is_some_and(|lines| lines.iter().sum::<usize>() == 1)
    }) && mentions.iter().sum::<usize>() == regions.len()
}

/// Which lines of `source` belong to a plain import statement or a static
/// `require` binding. `None` when an import cannot be read whole, or when it
/// renames the owner to a local the judged tests do not call it by.
fn import_lines(
    source: &str,
    test: &TypeScriptTest,
    owner_name: &str,
    names: &[&str],
) -> Option<Vec<bool>> {
    let mut marks = Vec::new();
    let mut open: Option<String> = None;
    for line in source.lines() {
        let starts = open.is_none()
            && line.strip_prefix("import").is_some_and(|rest| {
                rest.starts_with(|ch: char| ch.is_whitespace() || ch == '{' || ch == '*')
            });
        if open.is_none() && !starts {
            let binding = super::static_require_binding::is_static_require_binding_line(
                line,
                &test.imports_in_file,
            );
            // `const { owner: other } = require(...)` gives the owner a name
            // the scan below does not look for.
            if binding
                && line
                    .split_once(owner_name)
                    .is_some_and(|(_, rest)| rest.trim_start().starts_with(':'))
            {
                return None;
            }
            marks.push(binding);
            continue;
        }
        marks.push(true);
        let mut statement = open.take().unwrap_or_default();
        statement.push(' ');
        statement.push_str(line.trim());
        if side_effect_import(&statement) {
            continue;
        }
        match super::classifier::closed_import_statement(&statement) {
            Some(true) => {
                let words: Vec<&str> = statement
                    .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'))
                    .filter(|word| !word.is_empty())
                    .collect();
                if words.windows(3).any(|three| {
                    matches!(three, [from, "as", local] if *from == owner_name && !names.contains(local))
                }) {
                    return None;
                }
            }
            Some(false) => return None,
            None => open = Some(statement),
        }
    }
    open.is_none().then_some(marks)
}

/// `import './setup';` binds no name.
fn side_effect_import(statement: &str) -> bool {
    let rest = statement.trim().strip_prefix("import").unwrap_or("").trim();
    let rest = rest.strip_suffix(';').unwrap_or(rest);
    ['"', '\''].iter().any(|quote| {
        rest.strip_prefix(*quote)
            .and_then(|rest| rest.strip_suffix(*quote))
            .is_some_and(|path| !path.contains(*quote))
    })
}

/// Whether the expected-side text is the changed return's literal. `0` and
/// `-0` are equal numbers that `toBe` separates, so a zero must also be
/// spelled the same way.
fn same_literal(expected: &str, change: &ReturnedLiteralPin) -> bool {
    let expected = expected.trim();
    match scalar_constant(expected) {
        Some(ArmConstant::Number(value)) if value == 0.0 => {
            change.new_value == ArmConstant::Number(value)
                && expected.starts_with('-') == change.new_text.starts_with('-')
        }
        Some(value) => value == change.new_value,
        None => false,
    }
}

/// `true` when the word-bounded owner name occurs exactly once in the code
/// of the owner's module (comments and literals masked), not counting a
/// file-level export of the owner under its own name.
fn owner_named_once_in_code(owner: &TypeScriptOwner, root: &Path) -> bool {
    let Some(source) = crate::analysis::committed_source::read_source_bytes(root, &owner.file)
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(super::bounded_read::normalize_crlf)
    else {
        return false;
    };
    let exported = super::owner_export_line::owner_export_line_mentions(&source, &owner.name);
    super::classifier::word_occurrences(&ts_mask_literals_and_comments(&source), &owner.name)
        == 1 + exported
}

/// The finding line: what every exact assertion on the owner expects.
pub(crate) fn ts_returned_literal_already_expected_line(
    owner_name: &str,
    change: &ReturnedLiteralPin,
) -> String {
    format!(
        "Every related exact assertion on `{owner_name}` expects `{literal}`, the value the changed `return {literal}` yields for any input; an assertion that held on the replaced expression holds on the literal too, so no related test expects a result the edit changes.",
        literal = change.new_text
    )
}
