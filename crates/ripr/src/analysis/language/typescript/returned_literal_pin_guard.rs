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
//! assertions expecting that literal; the code of those files must name the
//! owner nowhere else but its import; no other source of the workspace may
//! name it outside a plain re-export; and the replaced expression must do
//! nothing but compute its value. A weaker assertion, a negated or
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
use super::pure_reads::{
    CalleeModules, READING_METHODS, Reads, effect_free_parameter_read, only_reads_whole,
    replaces_a_static_read,
};
use super::*;

/// The changed return: the literal it yields after the edit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReturnedLiteralPin {
    pub(crate) new_value: ArmConstant,
    /// The literal as written on the head side (`true`, `'guest'`).
    pub(crate) new_text: String,
    /// What the replaced expression reads through a name the module must
    /// answer for: a `.test(...)` regex, a called function, a global.
    pub(crate) old_reads: Reads,
    /// The new return is another condition, not a literal: `new_text` is
    /// then the result the edit cannot change where it held.
    pub(crate) clause_edit: bool,
    /// Where the owner catches a throw of the old expression: the parameters,
    /// by position, that every judged call must pass a string literal for,
    /// since the expression then cannot throw.
    pub(crate) strings_only: Vec<usize>,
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
    // The replaced expression must do nothing but compute its value, and read
    // one of the owner's parameters. A constant (`return NaN;` to `return
    // 0;`) gave every call another value, so an assertion expecting the new
    // literal failed before the edit and does tell the versions apart.
    let old_reads = effect_free_parameter_read(owner, old_text)?;
    let strings_only = only_return_on(owner, line, line_text, old_text, Some(&new_value))?;
    Some(ReturnedLiteralPin {
        new_value,
        new_text: new_text.to_string(),
        old_reads,
        clause_edit: false,
        strings_only,
    })
}

/// `Some` when the changed line replaced one returned condition by another
/// that keeps one boolean result wherever the old one gave it
/// ([`super::returned_clause_guard`]): `a && b` to `a || b` keeps `true`.
/// [`ts_returned_literal_already_expected`] reads it like a return of that
/// boolean.
pub(crate) fn returned_clause_pin(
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
    let old_text = returned_literal_text(old_line_text?)?;
    let (kept, old_reads) =
        super::returned_clause_guard::settled_result(owner, old_text, new_text)?;
    let strings_only = only_return_on(owner, line, line_text, old_text, None)?;
    Some(ReturnedLiteralPin {
        new_value: ArmConstant::Boolean(kept),
        new_text: kept.to_string(),
        old_reads,
        clause_edit: true,
        strings_only,
    })
}

/// `Some` when `line` holds one return of the owner itself, with the scalar
/// value `value` (`None` for any other expression). A nested callback's
/// `return true` is that callback's result, and a generator or concise arrow
/// is refused. Gives [`ReturnedLiteralPin::strings_only`].
fn only_return_on(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    old_text: &str,
    value: Option<&ArmConstant>,
) -> Option<Vec<usize>> {
    let source = owner.source_text.as_deref()?;
    let changed = line.checked_sub(owner.source_start_line())?;
    if source.lines().nth(changed).map(str::trim) != Some(line_text.trim()) {
        return None;
    }
    let found = owner_returns(&owner.file, source)?;
    // The old condition may have thrown for a tested input, and the owner's
    // `catch` returned the expected boolean (#21989). That does not matter for
    // an input the old expression cannot throw for. A new literal is the
    // expected value either way.
    let strings_only = if value.is_none() && found.guarded.contains(&changed) {
        super::caught_throws::string_parameters(owner, &found, old_text)?
    } else {
        Vec::new()
    };
    let mut on_line = found.returns.iter().filter(|(at, _)| *at == changed);
    let (_, now) = on_line.next()?;
    (on_line.next().is_none() && now.as_ref() == value).then_some(strings_only)
}

/// `true` when every assertion the related tests make on the owner expects
/// exactly the literal the changed return now yields, so none of them can
/// tell the edit from the expression it replaced. Anything this reader
/// cannot prove keeps the existing verdict (`false`).
pub(crate) fn ts_returned_literal_already_expected(
    change: &ReturnedLiteralPin,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: Option<&std::collections::HashMap<PathBuf, String>>,
    changed_paths: &[PathBuf],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let (Some(root), Some(sources)) = (workspace_root, sources) else {
        return false;
    };
    // The driver lists every changed path; a context that lists none cannot
    // say a test is unchanged.
    if changed_paths.is_empty() {
        return false;
    }
    let Some(module) = snapshot_text(root, &owner.file) else {
        return false;
    };
    // A second mention of the owner in its module may be a recursive call,
    // an alias or a wrapper that feeds the changed result through another
    // expression (`!isOdd(n - 1)`), where an assertion expecting the literal
    // can still tell the versions apart.
    // A default export can be imported under any name, which no name scan
    // follows.
    if module.contains("export default")
        || module.contains("export =")
        || module.contains(&format!("module.exports = {}", owner.name))
        || !owner_named_once_in_code(owner, &module)
        || quotes_the_name(&module, &owner.name)
        || !only_reads_whole(
            &change.old_reads,
            &owner.file,
            &module,
            &CalleeModules {
                sources,
                changed_paths,
                alias_map,
                root,
            },
        )
    {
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
            // An assertion that never names the owner checks something else:
            // no other source names the owner, the file names it only in the
            // judged checks, and the replaced expression has no effect.
            if !names_the_owner(assertion, &names, owner, &receivers) {
                continue;
            }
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
            let Some(arguments) = ts_observed_owner_call_arguments(
                candidate.test,
                assertion,
                &names,
                owner,
                &receivers,
            ) else {
                return false;
            };
            if !change.strings_only.iter().all(|&at| {
                arguments.get(at).is_some_and(|argument| {
                    matches!(scalar_constant(argument), Some(ArmConstant::Text(_)))
                })
            }) {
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
        && accounted
            .iter()
            .all(|file| owner_named_only_in_checks(file, owner, root, &[]))
        && no_other_source_names_owner(
            owner,
            accounted.iter().map(|file| file.test.file.as_path()),
            sources,
        )
        && {
            let mut imported =
                super::imported_recorders::ImportedModules::of(sources, alias_map, root);
            accounted.iter().all(|file| {
                super::imported_recorders::imports_no_recorder(
                    &file.test.file,
                    &mut imported,
                    |path| {
                        let path = normalized_path(path);
                        path != normalized_path(&owner.file)
                            && changed_paths
                                .iter()
                                .any(|changed| normalized_path(changed) == path)
                    },
                    may_record_a_read,
                )
            })
        }
        && !super::discovery::workspace_may_hold_component_sources(root)
}

/// Whether the observed expression of `assertion` spells a name the test
/// calls the owner by, or is unreadable. A local bound to an owner call does
/// not, but its binding line is a mention outside the judged checks.
fn names_the_owner(
    assertion: &TypeScriptAssertion,
    names: &[&str],
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> bool {
    assertion
        .observed_expression
        .as_deref()
        .is_none_or(|observed| {
            names
                .iter()
                .copied()
                .chain([owner.name.as_str()])
                .chain(receivers.iter().map(String::as_str))
                .any(|name| super::classifier::word_occurrences(observed, name) > 0)
        })
}

/// The analysed snapshot of `file`, decoded and with LF line ends.
pub(crate) fn snapshot_text(root: &Path, file: &Path) -> Option<String> {
    crate::analysis::committed_source::read_source_bytes(root, file)
        .ok()
        .flatten()
        .and_then(super::decode_source_bytes)
        .map(super::bounded_read::normalize_crlf)
}

pub(super) fn is_word(c: char) -> bool {
    crate::analysis::is_name_letter(c) || c == '_' || c == '$'
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !is_word(c))
        .filter(|word| !word.is_empty())
}

/// `true` when the module declares `ident` exactly once, at column zero, as
/// `const ident = /pattern/flags;` (optionally exported), with flags drawn
/// from `dimsuv` only: a global or sticky regex keeps `lastIndex` between
/// calls, so `.test` on it is not a pure read. A second binding of the name in
/// any scope refuses, and so does any other occurrence of the name that is not
/// a `<ident>.test(` call: a parameter, a destructured binding, a catch
/// binding or a re-export of the same name can shadow or alias the regex, and
/// none of them is followed by `.test(`.
pub(super) fn module_regex_const(module_source: &str, ident: &str) -> bool {
    if ident.is_empty() || !words(ident).any(|word| word == ident) {
        return false;
    }
    let masked = ts_mask_literals_and_comments(module_source);
    let mut declarations = 0usize;
    for (at, _) in masked.match_indices(ident) {
        let before = masked.get(..at).unwrap_or("");
        let after = masked.get(at + ident.len()..).unwrap_or("");
        if before.chars().next_back().is_some_and(is_word)
            || after.chars().next().is_some_and(is_word)
        {
            continue;
        }
        let declares = matches!(
            before.trim_end().rsplit(|c: char| !is_word(c)).next(),
            Some("const" | "let" | "var" | "function" | "class" | "type" | "interface" | "enum")
        );
        if declares {
            declarations += 1;
        } else if !after.starts_with(".test(") {
            return false;
        }
    }
    declarations == 1
        && module_source
            .lines()
            .filter(|line| regex_const_line(line, ident))
            .count()
            == 1
}

fn regex_const_line(line: &str, ident: &str) -> bool {
    let rest = line.strip_prefix("export ").unwrap_or(line);
    let Some(rest) = rest.strip_prefix("const ") else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix(ident) else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix('=') else {
        return false;
    };
    let rest = rest.trim_start();
    regex_literal_flags(rest).is_some_and(|flags| flags.chars().all(|c| "dimsuv".contains(c)))
}

/// The flags of `text` when it is exactly one regex literal and a `;`.
fn regex_literal_flags(text: &str) -> Option<&str> {
    let mut chars = text.char_indices().skip(1);
    let mut in_class = false;
    let mut end = None;
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '[' => in_class = true,
            ']' => in_class = false,
            '/' if !in_class => {
                end = Some(at);
                break;
            }
            _ => {}
        }
    }
    let end = end.filter(|end| *end > 1)?;
    if !text.starts_with('/') {
        return None;
    }
    let rest = text.get(end + 1..)?;
    let flags_len = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let (flags, tail) = rest.split_at_checked(flags_len)?;
    (tail.trim() == ";").then_some(flags)
}

/// `true` when no source of the workspace, other than the owner's module and
/// the test files judged here, spells the owner's name outside a re-export
/// under that name. Such a file may be a test ripr did not relate, or a
/// wrapper a test reaches the owner through. Strings and comments count. A
/// wrapper in a file discovery leaves out (a build directory, a generated
/// file) is not in `sources`, so a source that loads one refuses as
/// well.
pub(crate) fn no_other_source_names_owner<'a>(
    owner: &TypeScriptOwner,
    judged: impl Iterator<Item = &'a Path>,
    sources: &std::collections::HashMap<PathBuf, String>,
) -> bool {
    let own = normalized_path(&owner.file);
    let judged: Vec<String> = judged.map(normalized_path).collect();
    sources.iter().all(|(path, text)| {
        let path = normalized_path(path);
        !loads_an_undiscovered_path(text)
            && (path == own
                || judged.contains(&path)
                || super::classifier::word_occurrences(text, &owner.name)
                    == plain_reexport_mentions(text, &owner.name))
    })
}

/// `true` when `text` loads a path discovery never reads: one with a pruned
/// directory or a generated name. An alias prefix is not resolved, so
/// `@/build/safe`, `#build/safe` and `lib/build/safe` all count.
pub(crate) fn loads_an_undiscovered_path(text: &str) -> bool {
    text.match_indices(['\'', '"', '`']).any(|(at, quote)| {
        let (Some(before), Some(after)) = (text.get(..at), text.get(at + quote.len()..)) else {
            return true;
        };
        let before = before.trim_end();
        ["from", "import", "import(", "require(", "Actual(", "*/"]
            .iter()
            .any(|opener| before.ends_with(opener))
            && after.split_once(quote).is_some_and(|(path, _)| {
                path.split('/').any(|part| {
                    let part = part.trim_start_matches(['#', '@', '$', '~']);
                    part.contains(".generated")
                        || part.contains(".min")
                        || crate::config::is_typescript_dir_pruned_from_discovery(part)
                })
            })
    })
}
/// Mentions of `name` in plain re-exports: a member of an `export { .. }
/// from ..` list that keeps the name, and the path of that list or of an
/// `export * from ..` (`./isPromise.js` for a file named after its export).
pub(super) fn plain_reexport_mentions(text: &str, name: &str) -> usize {
    let in_path = |after: &str| {
        let Some(rest) = after.trim_start().strip_prefix("from") else {
            return 0;
        };
        let rest = rest.trim_start();
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '\'' | '"')) else {
            return 0;
        };
        rest.get(1..)
            .and_then(|rest| rest.split_once(quote))
            .map_or(0, |(path, _)| {
                super::classifier::word_occurrences(path, name)
            })
    };
    let lists: usize = text
        .split("export {")
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .filter(|(_, after)| after.trim_start().starts_with("from"))
        .map(|(members, after)| {
            in_path(after)
                + members
                    .split(',')
                    .filter(|member| member.trim() == name)
                    .count()
        })
        .sum();
    let stars: usize = text.split("export *").skip(1).map(in_path).sum();
    lists + stars
}

/// Whether every value the workspace reads from a call of `owner` reaches one
/// of `checks` and nothing else: the owner's module names it once and hands it
/// out under its own name only, each related test calls the owner itself, and
/// no other line of a related test file or another source names it. The checks
/// may use the matcher words `allowed` of [`UNREAD_CHECK_WORDS`].
pub(super) fn owner_result_reaches_only<'a>(
    owner: &'a TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'a>],
    checks: impl Fn(&TypeScriptRelatedCandidate<'a>, &TypeScriptAssertion) -> bool,
    allowed: &[&str],
    sources: &std::collections::HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> bool {
    let Some(module) = snapshot_text(root, &owner.file) else {
        return false;
    };
    if module.contains("export default")
        || module.contains("export =")
        || module.contains(&format!("module.exports = {}", owner.name))
        || !owner_named_once_in_code(owner, &module)
        || quotes_the_name(&module, &owner.name)
    {
        return false;
    }
    let mut accounted: Vec<AccountedFile<'a>> = Vec::new();
    for candidate in candidates {
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
                | TypeScriptRelationKind::ReExportChainFollowed
        ) || local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name)
        {
            return false;
        }
        let names = ts_owner_call_names(candidate, owner, alias_map, Some(root));
        let checked = candidate
            .test
            .assertions
            .iter()
            .filter(|assertion| checks(candidate, assertion));
        match accounted
            .iter_mut()
            .find(|file| file.test.file == candidate.test.file)
        {
            Some(file) => {
                file.names.extend(names);
                file.checks.extend(checked);
            }
            None => accounted.push(AccountedFile {
                test: candidate.test,
                names,
                checks: checked.collect(),
            }),
        }
    }
    accounted.iter().any(|file| !file.checks.is_empty())
        && accounted
            .iter()
            .all(|file| owner_named_only_in_checks(file, owner, root, allowed))
        && no_other_source_names_owner(
            owner,
            accounted.iter().map(|file| file.test.file.as_path()),
            sources,
        )
        && !super::discovery::workspace_may_hold_component_sources(root)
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
const UNREAD_CHECK_WORDS: [&str; 9] = [
    "try",
    "catch",
    "fail",
    "fails",
    "failing",
    "expectFailure",
    "resolves",
    "rejects",
    "extend",
];

/// Substrings of code that can count, replace or intercept what the replaced
/// expression did (a mock, spy or stub, a patched prototype, a proxy, a
/// coercion hook), or load the owner's module again.
const REPLACING_WORDS: [&str; 18] = [
    "mock",
    "spy",
    "stub",
    "vi.fn",
    "jest.fn",
    // `toHaveBeenCalledTimes`, `fn.calledOnce`, `fn.callCount`, `fn.calls`.
    "called",
    "callcount",
    ".calls",
    "__proto__",
    // `defineProperty`, `defineProperties`.
    "definepropert",
    "__define",
    "proxy",
    "valueof",
    "toprimitive",
    // `value instanceof Kind` calls `Kind[Symbol.hasInstance]`.
    "hasinstance",
    "importactual",
    "requireactual",
    "createrequire",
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
    allowed: &[&str],
) -> bool {
    let Some(source) = snapshot_text(root, &file.test.file) else {
        return false;
    };
    let masked = ts_mask_literals_and_comments(&source);
    if masked.lines().count() != source.lines().count()
        || UNREAD_CHECK_WORDS
            .iter()
            .filter(|word| !allowed.contains(word))
            .any(|word| super::classifier::word_occurrences(&masked, word) > 0)
        // An escape can spell any name.
        || source.contains("\\u")
        || !file.test.mocks_in_file.is_empty()
    {
        return false;
    }
    let lowered = masked.to_ascii_lowercase();
    if REPLACING_WORDS.iter().any(|word| lowered.contains(word))
        || patches_a_prototype(&masked)
        || replaces_a_static_read(&masked)
        || defines_a_read(&source, &masked)
    {
        return false;
    }
    let mut names = file.names.clone();
    names.sort_unstable();
    names.dedup();
    let Some(imports) = import_lines(&source, &masked, file.test, &owner.name, &names) else {
        return false;
    };
    // Code outside the imports may load the module again, or reach it through
    // a namespace object by a key no name scan sees.
    let namespaces: Vec<&str> = file
        .test
        .imports_in_file
        .iter()
        .filter(|import| import.namespace)
        .map(|import| import.local.as_str())
        .collect();
    if masked.lines().zip(&imports).any(|(text, import)| {
        !*import
            && (["import", "require"]
                .iter()
                .any(|word| super::classifier::word_occurrences(text, word) > 0)
                || namespaces.iter().any(|local| {
                    text_after_mentions(text, local).any(|rest| !rest.starts_with('.'))
                }))
    }) {
        return false;
    }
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
                    let end =
                        start + check.observed_file_len.unwrap_or(observed.len() as u32) as usize;
                    (text.line_for_offset(start), text.line_for_offset(end))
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

/// `true` when `code` spells `prototype` other than to finish a class it
/// declares itself: `Local.prototype.constructor = ..` for a `class` or
/// `function` of the file, or `Object.setPrototypeOf(local, ..)` for a local
/// that starts as an object literal. Neither reaches a built-in; a method the
/// new prototype brings along is [`defines_a_read`]'s to refuse.
fn patches_a_prototype(code: &str) -> bool {
    let lowered = code.to_ascii_lowercase();
    if lowered.len() != code.len() {
        return true;
    }
    lowered.match_indices("prototype").any(|(at, word)| {
        let (Some(before), Some(after)) = (code.get(..at), code.get(at + word.len()..)) else {
            return true;
        };
        let finishes_a_class = before.strip_suffix('.').is_some_and(|before| {
            let name = last_word(before);
            let receiver = before.strip_suffix(name).unwrap_or(before);
            after
                .strip_prefix(".constructor")
                .is_some_and(|rest| rest.trim_start().starts_with('='))
                && !receiver.trim_end().ends_with('.')
                && binds_only(code, name, |keyword, _| {
                    matches!(keyword, "class" | "function")
                })
        });
        let sets_a_local = before.ends_with("Object.set")
            && after.strip_prefix("Of(").is_some_and(|rest| {
                let name = rest.split(|c: char| !is_word(c)).next().unwrap_or("");
                rest.get(name.len()..)
                    .is_some_and(|rest| rest.trim_start().starts_with(','))
                    && binds_only(code, name, |keyword, rest| {
                        keyword == "const"
                            && rest
                                .trim_start()
                                .strip_prefix('=')
                                .is_some_and(|rest| rest.trim_start().starts_with('{'))
                    })
            });
        !finishes_a_class && !sets_a_local
    })
}

fn last_word(text: &str) -> &str {
    text.rsplit(|c: char| !is_word(c)).next().unwrap_or("")
}

/// Whether `name` is declared in `code`, every declaration of it satisfies
/// `kept` (its keyword and what follows the name), and nothing assigns it or
/// takes it as a parameter, which could make it another object.
fn binds_only(code: &str, name: &str, kept: impl Fn(&str, &str) -> bool) -> bool {
    if name.is_empty() {
        return false;
    }
    let mut declared = false;
    for (at, _) in code.match_indices(name) {
        let (Some(before), Some(after)) = (code.get(..at), code.get(at + name.len()..)) else {
            return false;
        };
        if before.chars().next_back().is_some_and(is_word)
            || after.chars().next().is_some_and(is_word)
        {
            continue;
        }
        let keyword = last_word(before.trim_end());
        if matches!(
            keyword,
            "const" | "let" | "var" | "class" | "function" | "import" | "as"
        ) {
            if !kept(keyword, after) {
                return false;
            }
            declared = true;
            continue;
        }
        let next = after.trim_start();
        // `name = ..`, `(name) => ..`, `(name) {`, `name: ..`, `{ name }`.
        if (next.starts_with('=') && !next.starts_with("==") && !before.ends_with('.'))
            || next.starts_with(':')
            || next.starts_with("=>")
            || next.strip_prefix(')').is_some_and(|rest| {
                let rest = rest.trim_start();
                rest.starts_with("=>") || rest.starts_with('{')
            })
            || before.trim_end().ends_with('{')
        {
            return false;
        }
    }
    declared
}

/// `true` when `code` may define what the replaced expression ran: a getter,
/// or its own version of one of the listed methods (`{ has() { .. } }`). Such
/// a definition can record that it was read.
fn defines_a_read(source: &str, code: &str) -> bool {
    text_after_mentions(code, "get").any(|rest| rest.starts_with(char::is_whitespace))
        || creates_with_a_getter(code)
        || READING_METHODS.iter().chain(&["toString"]).any(|method| {
            // Every mention must be a member read: `value.has(..)`, and
            // neither `{ has() {} }`, `{ 'has'() {} }` nor `value.has = ..`.
            let member_reads = code
                .match_indices(&format!(".{method}"))
                .filter_map(|(at, called)| code.get(at + called.len()..))
                .filter(|rest| {
                    let next = rest.trim_start();
                    !rest.starts_with(is_word) && (!next.starts_with('=') || next.starts_with("=="))
                })
                .count();
            quotes_the_name(source, method)
                || super::classifier::word_occurrences(code, method) > member_reads
        })
}

/// Whether `code` calls `Object.create` and holds a `get` that may be one of
/// its descriptors: `Object.create(base, { b: { get: () => .. } })`.
fn creates_with_a_getter(code: &str) -> bool {
    let packed: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    packed.contains("Object.create(")
        && [
            "{get:", ",get:", "{get(", ",get(", "{get}", ",get}", "{get,", ",get,",
        ]
        .iter()
        .any(|key| packed.contains(key))
}

/// Whether an imported file may hold an object that records what is read from
/// it, or replace a read. Production code spells `Object.prototype` and calls
/// `.valueOf()` without doing either, so only a write to a prototype and a
/// `valueOf` it defines count here.
fn may_record_a_read(source: &str, code: &str) -> bool {
    let packed: String = code
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let unread = packed.replace(".valueof(", "(");
    REPLACING_WORDS.iter().any(|word| unread.contains(word))
        || writes_a_prototype(&packed)
        || ["['prototype']", "[\"prototype\"]", "[`prototype`]"]
            .iter()
            .any(|quoted| source.contains(quoted))
        || replaces_a_static_read(code)
        || defines_a_read(source, code)
}

/// Whether `packed` (lower case, no white space) writes to a prototype:
/// `X.prototype.y = ..`, `X.prototype[..]`, `assign(X.prototype, ..)`,
/// `Object.setPrototypeOf(..)`. A local that is only named `prototype` is not
/// one.
fn writes_a_prototype(packed: &str) -> bool {
    packed.contains("setprototypeof")
        || packed.match_indices("prototype").any(|(at, word)| {
            let Some(after) = packed.get(at + word.len()..) else {
                return true;
            };
            let member = after
                .strip_prefix('.')
                .map_or(after, |rest| rest.trim_start_matches(is_word));
            after.starts_with('[')
                || (member.starts_with('=')
                    && !member.starts_with("==")
                    && (after.starts_with('.')
                        || packed.get(..at).is_none_or(|before| before.ends_with('.'))))
                || (after.starts_with(',')
                    && packed.get(..at).is_some_and(|before| {
                        before
                            .rsplit(['(', ';', '{', '}'])
                            .nth(1)
                            .is_some_and(|call| {
                                call.ends_with("assign") || call.ends_with("defineproperties")
                            })
                    }))
        })
}

/// What follows each word-bounded mention of `name` in `text`.
pub(super) fn text_after_mentions<'a>(
    text: &'a str,
    name: &'a str,
) -> impl Iterator<Item = &'a str> {
    text.match_indices(name).filter_map(move |(at, _)| {
        let rest = text.get(at + name.len()..)?;
        (!text.get(..at)?.chars().next_back().is_some_and(is_word)
            && !rest.chars().next().is_some_and(is_word))
        .then_some(rest)
    })
}

/// Which lines of `source` belong to a plain import statement or a static
/// `require` binding. `None` when an import cannot be read whole, or when it
/// renames the owner to a local the judged tests do not call it by.
pub(crate) fn import_lines(
    source: &str,
    masked: &str,
    test: &TypeScriptTest,
    owner_name: &str,
    names: &[&str],
) -> Option<Vec<bool>> {
    let mut marks = Vec::new();
    let mut open: Option<String> = None;
    for (line, code) in source.lines().zip(masked.lines()) {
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
                && text_after_mentions(line, owner_name)
                    .any(|rest| rest.trim_start().starts_with(':'))
            {
                return None;
            }
            marks.push(binding);
            continue;
        }
        marks.push(true);
        let mut statement = open.take().unwrap_or_default();
        statement.push(' ');
        // A commented-out name inside the braces (`// isBlob,`) is no code.
        statement.push_str(code.trim());
        if side_effect_import(&statement) {
            continue;
        }
        match super::classifier::closed_import_statement(&statement) {
            Some(true) => {
                let words: Vec<&str> = statement
                    .split(|ch: char| {
                        !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
                    })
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

/// `true` when `source` spells `name` as a whole string (`self["f"](0)`).
pub(crate) fn quotes_the_name(source: &str, name: &str) -> bool {
    ['"', '\'', '`']
        .iter()
        .any(|quote| source.contains(&format!("{quote}{name}{quote}")))
}

/// `true` when the word-bounded owner name occurs exactly once in the code
/// of the owner's module (comments and literals masked), not counting a
/// file-level export of the owner under its own name.
pub(crate) fn owner_named_once_in_code(owner: &TypeScriptOwner, source: &str) -> bool {
    let exported = super::owner_export_line::owner_export_line_mentions(source, &owner.name);
    super::classifier::word_occurrences(&ts_mask_literals_and_comments(source), &owner.name)
        == 1 + exported
}

/// The `discriminate` stage summary for the same reading.
pub(crate) const RETURNED_LITERAL_EXPECTED_SUMMARY: &str = "TypeScript preview adapter: strong oracle found but every exact assertion expects the literal the changed return now yields; no related test expects a result the edit changes.";

/// The finding line: what every exact assertion on the owner expects, and the
/// case to add.
pub(crate) fn ts_returned_literal_already_expected_missing(
    owner_name: &str,
    change: &ReturnedLiteralPin,
) -> String {
    if change.clause_edit {
        return format!(
            "Every related exact assertion on `{owner_name}` already expects `{kept}`, and the changed return gives `{kept}` wherever the replaced one did, so a test that passed before the edit still passes after it. Add a case where only the replaced return gives `{other}`, and expect `{other}`.",
            kept = change.new_text,
            other = change.new_value != ArmConstant::Boolean(true),
        );
    }
    format!(
        "Every related exact assertion on `{owner_name}` already expects `{literal}`, which the changed `return {literal}` yields for any input, so a test that passed before the edit still passes after it. Add a case where the replaced expression gives another result, and expect that result.",
        literal = change.new_text
    )
}

/// The next step that goes with [`ts_returned_literal_already_expected_missing`].
pub(crate) fn returned_literal_next_step(change: &ReturnedLiteralPin) -> &'static str {
    if change.clause_edit {
        crate::domain::RETURNED_CLAUSE_NEXT_STEP
    } else {
        crate::domain::RETURNED_LITERAL_NEXT_STEP
    }
}
