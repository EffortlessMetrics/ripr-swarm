//! Hands a credited finding to `version_run`: does any assertion give
//! another result on the old owner than on the new one?
//!
//! The reading only withdraws credit. It needs one replaced line inside a
//! plain function or a member of a class, every assertion of every oracle-eligible related test, no
//! owner call in test code that ripr did not extract, and test files that
//! leave the built-ins the reading used alone.
//! [`ts_call_tells_versions_apart`] asks the same of one written call.

use super::super::{
    TypeScriptOwnerPathDisposition, TypeScriptRelationKind,
    discovery::{is_test_file, resolve_relative_specifier},
    paths::normalized_path,
};
use super::{
    OracleKind, OracleStrength, OwnerKind, OwnerLineContext, Path, PathBuf, TsAliasMap,
    TypeScriptAssertion, TypeScriptOwner, TypeScriptRelatedCandidate, TypeScriptTest,
    owner_mentions::{
        Read, another_test_may_run_owner, built_in_members, calls_only_the_owner,
        expected_moves_with_owner, identifier_offsets, other_names_of_owner,
        owner_call_left_unread, runs_only_by_name,
    },
    ts_mask_literals_and_comments, ts_owner_call_names, unshadowed_owner_namespace_receivers,
};
use crate::analysis::language::typescript::replaced_builtins::may_replace_a_builtin;
use crate::analysis::language::typescript::runtime_skip::SKIPPED_IN_BODY;
use crate::analysis::language::typescript::version_run::{
    BeforeEdit, Equality, Load, MAX_ASSERTIONS, NO_THROW, Observed, ObservingFile, OwnerVersions,
    ReturnsExpected, assertion_that_notices, change_is_unseen, names_from_around, results_differ,
    runs_as_read, versions_that_return,
};
use std::{collections::HashMap, ops::Range};

/// Matchers that compare arrays and objects by content, so equal content on
/// both versions is the same outcome.
const CONTENT_MATCHERS: [&str; 8] = [
    "toEqual",
    "toStrictEqual",
    "toMatchObject",
    "toHaveLength",
    "toHaveProperty",
    "deepEqual",
    "deepStrictEqual",
    "toMatchInlineSnapshot",
];

/// How one test file names the owner, and the 1-based line of each of its
/// observed expressions.
#[derive(Default)]
struct OwnerMentions<'a> {
    names: Vec<&'a str>,
    expected: Vec<String>,
    lines: Vec<usize>,
}

/// One changed line of the owner's file; without `old_text` the change added
/// it.
pub(super) struct ReplacedLine<'a> {
    pub(super) number: usize,
    pub(super) text: &'a str,
    pub(super) old_text: Option<&'a str>,
    /// The call `old_text` leaves out, when that text is not the old line.
    pub(super) left_out: Option<(&'a str, &'a str)>,
    /// The whole file before the edit, where the tested values count too.
    pub(super) before_edit: Option<&'a str>,
}

/// Whether the old line could stand in the new owner: every name it reads from
/// around it is still there. Then the old line decides, also when a test tells
/// it from the new one. So does a line whose names are not read.
pub(super) fn still_runs(
    old_line: &str,
    owner: &TypeScriptOwner,
    sources: Option<&HashMap<PathBuf, String>>,
) -> bool {
    let (Some(text), Some(file)) = (
        owner
            .source_text
            .as_deref()
            .map(ts_mask_literals_and_comments),
        sources.and_then(|sources| sources.get(&owner.file)),
    ) else {
        return true;
    };
    names_from_around(&owner.file, file, old_line).is_none_or(|names| {
        names
            .iter()
            .all(|name| !identifier_offsets(&text, name).is_empty())
    })
}

/// `return helper(result, same);` without its call, and the text of both:
/// `("  return result;", "helper(result, same)", "result")`. A line of a
/// larger edit has no old line to run, so the question is whether a tested
/// input needs the call at all (#21242).
pub(super) fn without_returned_call(line: &str) -> Option<(String, &str, &str)> {
    let code = ts_mask_literals_and_comments(line);
    if code.len() != line.len() {
        return None;
    }
    let start = code.find(|c: char| !c.is_whitespace())?;
    let rest = code.get(start..)?.strip_prefix("return ")?;
    let call = rest.trim_end().strip_suffix(';')?.trim();
    let at = start + "return ".len() + (rest.len() - rest.trim_start().len());
    let open = call.find('(')?;
    let callee = call.get(..open)?;
    if callee.is_empty()
        || !callee
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        || callee.starts_with(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    let mut depth = 0usize;
    let mut first = None;
    let mut close = None;
    for (index, c) in call.char_indices().skip_while(|(index, _)| *index < open) {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    first.get_or_insert(index);
                    close = Some(index);
                    break;
                }
            }
            ',' if depth == 1 => {
                first.get_or_insert(index);
            }
            _ => {}
        }
    }
    // Anything after the call reads its result (`helper(xs).length`).
    if close? + 1 != call.len() {
        return None;
    }
    let argument = line.get(at + open + 1..at + first?)?.trim();
    if argument.is_empty() || argument.starts_with("...") {
        return None;
    }
    Some((
        format!("{}return {argument};", line.get(..start)?),
        line.get(at..at + call.len())?,
        argument,
    ))
}

/// The name of the code that runs the owner: a constructor runs wherever the
/// class is named.
fn run_name(owner: &TypeScriptOwner) -> &str {
    match owner.class_name.as_deref() {
        Some(class) if owner.name == "constructor" => class,
        _ => &owner.name,
    }
}

/// The sentence for a change that no related assertion can see.
pub(super) fn ts_change_unseen_by_tested_inputs(
    line: &ReplacedLine<'_>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: Option<&HashMap<PathBuf, String>>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    changed_paths: &[PathBuf],
) -> Option<String> {
    let root = workspace_root?;
    match owner.owner_kind {
        OwnerKind::Function | OwnerKind::ArrowFunction => {}
        // Any code that names the member may run it on an object of its own.
        OwnerKind::Method | OwnerKind::ClassMethod
            if owner.class_name.is_some()
                && !member_named_elsewhere(owner, sources?)
                && !named_by_a_string(run_name(owner), sources?) => {}
        _ => return None,
    }
    let run_name = run_name(owner);
    let mut versions = owner_versions(
        line.number,
        line.text,
        line.old_text.unwrap_or_default(),
        owner,
        root,
        changed_paths,
    )?;
    versions.before_edit = line.before_edit.and_then(|source| {
        Some(BeforeEdit {
            source: source.to_string(),
            line: match line.old_text {
                Some(old) => Some(sole_line(source, old)?),
                None => None,
            },
        })
    });
    let asked = candidates.iter().filter(|one| one.relation.uses_oracle());
    if asked.map(|one| one.test.assertions.len()).sum::<usize>() > MAX_ASSERTIONS {
        return None;
    }
    // Each test file once: its path, its text and that text without literals.
    let mut texts: Vec<(&Path, String, String)> = Vec::new();
    let mut files: Vec<ObservingFile> = Vec::new();
    let mut mentions: Vec<OwnerMentions<'_>> = Vec::new();
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let test = candidate.test;
        if test.assertions.is_empty() {
            continue;
        }
        if !texts.iter().any(|(path, ..)| *path == test.file) {
            let source = analyzed_test_source(root, &test.file)?;
            let code = ts_mask_literals_and_comments(&source);
            texts.push((&test.file, source, code));
        }
        let (_, source, code) = texts.iter().find(|(path, ..)| *path == test.file)?;
        for assertion in &test.assertions {
            // Any other strong kind (a mock call, a rejection) is not a
            // returned value or a callback's error. A weaker assertion can
            // still fail on one version alone, so it is read as well.
            if assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                && !matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactValue | OracleKind::WholeObjectEquality
                )
                && !(assertion.oracle_kind == OracleKind::ExactErrorVariant
                    && assertion.matcher.starts_with("toThrow"))
            {
                return None;
            }
            // An expected side that names the owner can move with the edit.
            let moves = |text: &Option<String>| {
                text.as_deref()
                    .map(ts_mask_literals_and_comments)
                    .is_some_and(|text| !identifier_offsets(&text, run_name).is_empty())
            };
            // ripr records no expected side for a negated matcher, or for a
            // name that a table around the test binds.
            let unrecorded = unrecorded_expected(source, code, assertion);
            if assertion.has_dynamic_matcher_arg
                && assertion.dynamic_expected_text.is_none()
                && unrecorded.is_none()
                || moves(&assertion.expected_value_or_variant)
                || moves(&assertion.dynamic_expected_text)
                || moves(&unrecorded)
            {
                return None;
            }
            let throws = assertion.matcher.starts_with("toThrow");
            let observed = Observed {
                text: assertion.observed_expression.clone()?,
                start: assertion.observed_start,
                by_content: CONTENT_MATCHERS.contains(&assertion.matcher.as_str()),
                expected: (assertion.matcher == "toBe")
                    .then(|| {
                        let written = assertion.expected_value_or_variant.clone();
                        written
                            .or_else(|| assertion.dynamic_expected_text.clone())
                            .or_else(|| unrecorded.clone())
                    })
                    .flatten(),
                computed: assertion
                    .dynamic_expected_text
                    .clone()
                    .or_else(|| unrecorded.clone()),
                throws,
                // `unrecorded` is the side of a negated matcher.
                equality: whole_equality(assertion)
                    .filter(|_| unrecorded.is_none())
                    // Jasmine's `toEqual` sees classes and `undefined` members.
                    .filter(|(equality, _)| {
                        *equality != Equality::Content || !source.contains("jasmine")
                    }),
            };
            match files.iter_mut().find(|file| file.path == test.file) {
                Some(file) => file.observed.push(observed),
                None => {
                    files.push(ObservingFile {
                        path: test.file.clone(),
                        source: source.clone(),
                        receivers: unshadowed_owner_namespace_receivers(
                            test,
                            owner,
                            alias_map,
                            workspace_root,
                        ),
                        observed: vec![observed],
                    });
                    mentions.push(OwnerMentions::default());
                }
            }
            let at = files.iter().position(|file| file.path == test.file)?;
            let named = mentions.get_mut(at)?;
            named.names.push(run_name);
            named.names.extend(ts_owner_call_names(
                candidate,
                owner,
                alias_map,
                workspace_root,
            ));
            named.expected.extend(
                [
                    &assertion.expected_value_or_variant,
                    &assertion.dynamic_expected_text,
                ]
                .into_iter()
                .filter_map(|text| text.as_deref())
                .map(str::to_string)
                .chain(unrecorded),
            );
            named.lines.push(assertion.line);
        }
    }
    // A member is named by no other name, and a class that is only made does
    // not run it.
    let other_names = if sources.is_some_and(|sources| runs_only_by_name(owner, sources)) {
        Vec::new()
    } else {
        other_names_of_owner(owner, &versions.new_source)
    };
    for (file, named) in files.iter().zip(&mut mentions) {
        named.names.extend(other_names.iter().map(String::as_str));
        let expected: Vec<&str> = named.expected.iter().map(String::as_str).collect();
        if expected_moves_with_owner(&file.source, &named.names, &expected) {
            return None;
        }
    }
    let test_sources: Vec<String> = files.iter().map(|file| file.source.clone()).collect();
    let mut judged = Vec::new();
    for file in &files {
        let observed = file.observed.iter().map(|o| (o.text.clone(), o.start));
        judged.push((file.path.clone(), observed.collect::<Vec<_>>()));
    }
    let unseen = change_is_unseen(versions, files)?;
    let judged: Vec<(&Path, Vec<Read<'_>>)> = judged
        .iter()
        .zip(&mentions)
        .zip(
            test_sources
                .iter()
                .zip(&unseen.ran)
                .zip(&unseen.initializers),
        )
        .map(
            |(((path, observed), named), ((source, ran), initializers))| {
                let observed = observed.iter().map(|(text, start)| (text.as_str(), *start));
                let mut reads = places(observed, &named.lines);
                let part = |part: &Range<u32>, held| {
                    let start = part.start as usize;
                    Some(Read {
                        text: source.get(start..part.end as usize)?,
                        start: Some(start),
                        line: 1,
                        held,
                    })
                };
                reads.extend(ran.iter().filter_map(|ran| part(ran, false)));
                reads.extend(initializers.iter().filter_map(|read| part(read, true)));
                (path.as_path(), reads)
            },
        )
        .collect();
    // A test may call the owner on lines of its own; the reading tells which
    // of them it ran.
    if (judged.iter().zip(&mentions).zip(&test_sources))
        .any(|(((_, reads), named), source)| owner_call_left_unread(source, &named.names, reads))
    {
        return None;
    }
    if sources.is_some_and(|sources| another_test_may_run_owner(owner, &judged, sources, alias_map))
    {
        return None;
    }
    if unseen.globals.iter().any(|global| {
        test_sources
            .iter()
            .any(|source| !source_only_reads_global(source, global))
    }) {
        return None;
    }
    // The assertions of an object that changes read what the calls before them
    // left there.
    if let Some(moved) = unseen.moved {
        let advice = if moved {
            "It does leave another object behind: check the part that differs."
        } else {
            "Add calls on which it leaves another result or another object."
        };
        // The other lines of a larger edit may still change a result.
        let same = if line.old_text.is_some() {
            "before and after the change, so they pass on both versions"
        } else {
            "with and without the added line, so they pass either way"
        };
        return Some(format!(
            "The tests run `{run_name}`, but every value their assertions read is the same {same}. {advice}"
        ));
    }
    let without;
    let (same, before, after) = if let Some((call, argument)) = line.left_out {
        without = format!(
            "the code returns the same value with `{argument}` in place of `{call}`, so it passes either way. Add an input that needs the call."
        );
        (without.as_str(), "without the call", "with it")
    } else if line.old_text.is_some() {
        (
            "the old and the changed code return the same value, so it passes on both versions. Add an input on which the two versions differ.",
            "before the change",
            "after it",
        )
    } else {
        (
            "the code returns the same value with and without the added line, so it passes either way. Add an input on which the line changes the result.",
            "without the line",
            "with it",
        )
    };
    let example = match unseen.example {
        Some(example) => format!(
            " For example, `{}` gives `{}` {before} and `{}` {after}.",
            example.call, example.before, example.after
        ),
        None => String::new(),
    };
    Some(format!(
        "Every related assertion calls `{run_name}` with inputs on which {same}{example}",
    ))
}

/// Whether `text` leaves the built-in `name` alone: it calls it or reads its
/// members, and never writes, rebinds or names it in a string.
fn source_only_reads_global(text: &str, name: &str) -> bool {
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

/// The matchers that compare two whole values.
const EQUALITIES: [(&str, Equality); 5] = [
    ("toBe", Equality::Same),
    ("strictEqual", Equality::Same),
    ("toEqual", Equality::Content),
    ("toStrictEqual", Equality::StrictContent),
    ("deepStrictEqual", Equality::StrictContent),
];

/// Words of a test file that may put other code in place of what it names.
const REPLACES_CODE: [&str; 6] = [
    "spyOn",
    "stubGlobal",
    "useFakeTimers",
    "defineProperty",
    "extend",
    "addEqualityTesters",
];

/// The first candidate with a strong equality that passes on the changed owner
/// and fails on the old one, for the inputs its test writes (#22921).
pub(super) fn ts_test_that_notices(
    line: &ReplacedLine<'_>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    sources: Option<&HashMap<PathBuf, String>>,
    changed_paths: &[PathBuf],
) -> Option<usize> {
    let root = workspace_root?;
    let mut files: Vec<ObservingFile> = Vec::new();
    // The candidate behind each assertion of each file.
    let mut origin: Vec<Vec<usize>> = Vec::new();
    let mut skipped: Vec<&Path> = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let test = candidate.test;
        let mut equalities: Vec<Observed> = test.assertions.iter().filter_map(equality).collect();
        let throw_checks = test.assertions.iter().filter(|it| checks_a_throw(it));
        if throw_checks.clone().next().is_some() {
            let source = analyzed_test_source(root, &test.file)?;
            equalities.extend(throw_checks.filter_map(|check| throw_check(check, &source)));
        }
        if !candidate.relation.uses_oracle()
            || equalities.is_empty()
            || skipped.contains(&test.file.as_path())
        {
            continue;
        }
        // What the runner loads first can replace the code.
        if !sources.is_some_and(|sources| runs_as_read(root, &test.file, sources)) {
            skipped.push(&test.file);
            continue;
        }
        let at = match files.iter().position(|file| file.path == test.file) {
            Some(at) => at,
            None => {
                let source = analyzed_test_source(root, &test.file)?;
                let code = ts_mask_literals_and_comments(&source);
                if REPLACES_CODE
                    .iter()
                    .any(|word| !identifier_offsets(&code, word).is_empty())
                    || may_replace_a_builtin(&source)
                {
                    skipped.push(&test.file);
                    continue;
                }
                files.push(ObservingFile {
                    path: test.file.clone(),
                    source,
                    receivers: unshadowed_owner_namespace_receivers(
                        test,
                        owner,
                        alias_map,
                        workspace_root,
                    ),
                    observed: Vec::new(),
                });
                origin.push(Vec::new());
                files.len() - 1
            }
        };
        let file = files.get_mut(at)?;
        for observed in equalities {
            if observed.throws || !is_negated(&file.source, &observed) {
                file.observed.push(observed);
                origin.get_mut(at)?.push(index);
            }
        }
    }
    let texts: Vec<String> = files.iter().map(|file| file.source.clone()).collect();
    let mut versions = owner_versions(
        line.number,
        line.text,
        line.old_text?,
        owner,
        root,
        changed_paths,
    )?;
    versions.load = imported_file(
        root.to_path_buf(),
        &owner.file,
        changed_paths,
        Twins::Refused,
    );
    let (at, place, globals) = assertion_that_notices(versions, files)?;
    let source = texts.get(at)?;
    globals
        .iter()
        .all(|global| source_only_reads_global(source, global))
        .then(|| origin.get(at)?.get(place).copied())
        .flatten()
}

/// The test that notices the replaced line when no test is related to `owner`
/// but the code of one leads to it (`caller_reach`, #23218): through a value
/// that `beforeEach` computes, or a table of functions.
#[allow(
    clippy::too_many_arguments,
    reason = "the inputs of one classification, passed on as they are"
)]
pub(super) fn ts_test_behind_a_caller<'t>(
    number: usize,
    text: &str,
    old_text: Option<&str>,
    owner: &TypeScriptOwner,
    context: &OwnerLineContext<'_>,
    tests: &'t [TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    sources: Option<&HashMap<PathBuf, String>>,
) -> Option<TypeScriptRelatedCandidate<'t>> {
    let reach = context.caller_reach.as_ref()?;
    if !context.related_candidates.is_empty()
        || !context.single_line_replacement
        || context.builtins_patched_elsewhere
    {
        return None;
    }
    let candidates: Vec<TypeScriptRelatedCandidate<'t>> = tests
        .iter()
        .filter(|test| test.file == reach.test_file)
        .map(|test| {
            TypeScriptRelatedCandidate::with_owner_path(
                test,
                TypeScriptRelationKind::ModuleEntryCall,
                TypeScriptOwnerPathDisposition::ModuleEntryPath,
            )
        })
        .collect();
    let line = ReplacedLine {
        number,
        text,
        old_text,
        left_out: None,
        before_edit: None,
    };
    let noticed = ts_test_that_notices(
        &line,
        owner,
        &candidates,
        alias_map,
        workspace_root,
        sources,
        &context.changed_paths,
    )?;
    candidates.get(noticed).copied()
}

/// A strong equality with its expected side as the test writes it.
fn equality(assertion: &TypeScriptAssertion) -> Option<Observed> {
    let (equality, expected) = whole_equality(assertion)?;
    if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() || assertion.settles_subject
    {
        return None;
    }
    Some(Observed {
        text: assertion.observed_expression.clone()?,
        start: Some(assertion.observed_start?),
        by_content: equality != Equality::Same,
        expected: None,
        computed: Some(expected.clone()),
        throws: false,
        equality: Some((equality, expected)),
    })
}

/// `expect(callback).toThrow(..)`. The reader looks at the written call again,
/// so this only finds the candidates.
pub(super) fn checks_a_throw(assertion: &TypeScriptAssertion) -> bool {
    matches!(assertion.matcher.as_str(), "toThrow" | "toThrowError")
        && !assertion.settles_subject
        && assertion.observed_start.is_some()
}

/// The throw check with its argument as the test writes it, or nothing in it.
fn throw_check(assertion: &TypeScriptAssertion, source: &str) -> Option<Observed> {
    let text = assertion.observed_expression.clone()?;
    let start = assertion.observed_start?;
    let after = source.get(start as usize..)?.strip_prefix(&text)?;
    let after = after.trim_start().trim_start_matches(',').trim_start();
    let matcher = after.strip_prefix(')')?.trim_start().strip_prefix('.')?;
    let (negated, matcher) = match matcher.strip_prefix("not.") {
        Some(matcher) => (true, matcher),
        None => (false, matcher),
    };
    let argument = matcher
        .strip_prefix(&assertion.matcher)?
        .strip_prefix('(')?;
    let argument = argument.lines().next()?.trim_end();
    let argument = argument.trim_end_matches(';').strip_suffix(')')?;
    let argument = match (negated, argument.trim()) {
        (false, _) => argument,
        (true, "") => NO_THROW,
        (true, _) => return None,
    };
    Some(Observed {
        text,
        start: Some(start),
        by_content: false,
        expected: None,
        computed: Some(argument.to_string()),
        throws: true,
        equality: None,
    })
}

/// The equality of an assertion that is not negated, with its expected side.
fn whole_equality(assertion: &TypeScriptAssertion) -> Option<(Equality, String)> {
    let (_, equality) = EQUALITIES
        .iter()
        .find(|(matcher, _)| *matcher == assertion.matcher)?;
    let expected = assertion.expected_value_or_variant.as_ref();
    let expected = expected.or(assertion.dynamic_expected_text.as_ref())?;
    Some((*equality, expected.clone()))
}

/// Whether `not` stands between the observed expression and its matcher, or
/// the expression does not stand where it was read.
fn is_negated(source: &str, observed: &Observed) -> bool {
    let after = observed
        .start
        .and_then(|start| source.get(start as usize..)?.strip_prefix(&observed.text))
        .and_then(|after| after.split_once('('));
    after.is_none_or(|(chain, _)| chain.split('.').any(|word| word.trim() == "not"))
}

/// Whether a call of `owner` with these written arguments returns another
/// value on the old line than on the new one. `None` when that is not read.
pub(super) fn ts_call_tells_versions_apart(
    line: &ReplacedLine<'_>,
    owner: &TypeScriptOwner,
    arguments: &[String],
    workspace_root: Option<&Path>,
) -> Option<bool> {
    results_differ(called_versions(line, owner, workspace_root)?, arguments)
}

/// Which version returns the value `expected` writes for a call with these
/// written arguments (#22299). `None` when that is not read.
pub(super) fn ts_versions_that_return(
    line: &ReplacedLine<'_>,
    owner: &TypeScriptOwner,
    arguments: &[String],
    expected: &str,
    workspace_root: Option<&Path>,
) -> Option<ReturnsExpected> {
    versions_that_return(
        called_versions(line, owner, workspace_root)?,
        arguments,
        expected,
    )
}

/// Both versions of a function a test can call.
fn called_versions(
    line: &ReplacedLine<'_>,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<OwnerVersions> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    owner_versions(
        line.number,
        line.text,
        line.old_text?,
        owner,
        workspace_root?,
        // This answer can grant credit, so it follows no import.
        &[],
    )
}

/// Where `text` first stands in `source` on 1-based `line` or below.
fn offset_from_line(source: &str, text: &str, line: usize) -> Option<usize> {
    let above: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    Some(above + source.get(above..)?.find(text)?)
}

/// Whether every assertion of `test` compares a literal with itself, nothing
/// else in it can fail, and it calls nothing but the owner beside them.
fn checks_nothing(test: &TypeScriptTest, owner: &str) -> bool {
    !test.assertions.is_empty()
        && test.assertions.iter().all(|assertion| {
            assertion
                .observed_expression
                .as_deref()
                .is_some_and(|observed| super::always_passes(test, assertion, observed))
        })
        && calls_only_the_owner(&test.body_text, owner)
}

/// Whether `test` starts by ending itself as skipped (`t.skip("why")`), so no
/// check in it fails the run. `slow && t.skip()` may not be taken, and `t.skip`
/// of `tape` skips one check alone.
fn skips_itself(test: &TypeScriptTest, source: &str) -> bool {
    let text = test.body_text.as_str();
    let opens = ["=> {", ") {"].into_iter();
    let start = opens.filter_map(|open| text.find(open).map(|at| at + open.len()));
    let read = || {
        let (head, body) = text.split_at_checked(start.min()?)?;
        let (call, reason) = body.trim_start().split_once('(')?;
        let reason = reason.split_once(')')?.0.trim();
        let is_plain = call.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
        let is_skip = matches!(call.rsplit('.').next()?, "skip" | "todo" | "fixme");
        let receiver = call.split('.').next()?;
        // `(t) => {`, or `"title", t => {`.
        let has_brackets = head.ends_with(") => {") || head.ends_with(") {");
        let params = head.rsplit(if has_brackets { '(' } else { ',' }).next()?;
        let names = |runner: &str| source.contains(runner);
        let is_context = receiver == "this"
            || receiver == "test" && names("@playwright/test")
            || (names("node:test") || names("vitest"))
                && !identifier_offsets(params, receiver).is_empty();
        let quote = reason.chars().next().unwrap_or('"');
        let is_text = reason.is_empty()
            || "\"'`".contains(quote)
                && reason.ends_with(quote)
                && reason.matches(quote).count() == 2;
        Some(is_plain && is_skip && is_context && is_text)
    };
    let guard = test.conditional_registration.as_deref();
    guard.is_some_and(|guard| guard.contains(SKIPPED_IN_BODY)) && read().unwrap_or(false)
}

/// Whether a test may run the owner outside the assertions of `candidates`.
/// A reading that judged those assertions alone then has no answer.
pub(super) fn ts_another_use_may_notice(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
) -> bool {
    let mut judged: Vec<(&Path, Vec<Read<'_>>)> = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        let reads = test.assertions.iter().filter_map(|assertion| {
            Some(Read {
                text: assertion.observed_expression.as_deref()?,
                start: assertion.observed_start.map(|start| start as usize),
                line: assertion.line,
                held: false,
            })
        });
        match judged.iter_mut().find(|(path, _)| *path == test.file) {
            Some((_, all)) => all.extend(reads),
            None => judged.push((&test.file, reads.collect())),
        }
        // `f(0); expect("a").toBe("a")` passes whatever `f` returns.
        if let Some(source) = sources.get(&test.file)
            && (checks_nothing(test, &owner.name) || skips_itself(test, source))
            && let Some((_, all)) = judged.iter_mut().find(|(path, _)| *path == test.file)
            && let Some(start) = offset_from_line(source, &test.body_text, test.line)
        {
            all.push(Read {
                text: &test.body_text,
                start: Some(start),
                line: test.line,
                held: false,
            });
        }
    }
    another_test_may_run_owner(owner, &judged, sources, alias_map)
}

fn places<'a>(
    observed: impl Iterator<Item = (&'a str, Option<u32>)>,
    lines: &[usize],
) -> Vec<Read<'a>> {
    observed
        .zip(lines)
        .map(|((text, start), &line)| Read {
            text,
            start: start.map(|start| start as usize),
            line,
            held: false,
        })
        .collect()
}

/// Whether code outside the test files names the member a second time. The
/// `push` of `this.items.push(n)` is the array's own when the file declares
/// `items` as one.
fn member_named_elsewhere(owner: &TypeScriptOwner, sources: &HashMap<PathBuf, String>) -> bool {
    let name = run_name(owner);
    let named: usize = sources
        .iter()
        .filter(|(path, text)| !is_test_file(path) && text.contains(name))
        .map(|(path, text)| {
            let code = ts_mask_literals_and_comments(text);
            identifier_offsets(&code, name).len() - built_in_members(path, &code, name).len()
        })
        .sum();
    named != 1
}

/// Whether a test file writes the member's name as a string that can read it:
/// `toHaveProperty("fee", 0)`, `order["fee"]`. A title is no such string.
fn named_by_a_string(name: &str, sources: &HashMap<PathBuf, String>) -> bool {
    sources
        .iter()
        .filter(|(path, _)| is_test_file(path))
        .any(|(_, text)| {
            text.match_indices(name).any(|(at, _)| {
                let before = text.get(..at).unwrap_or_default();
                let after = text.get(at + name.len()..).unwrap_or_default();
                let is_quoted = before.ends_with(['"', '\'', '`'])
                    && after.starts_with(['"', '\'', '`', '.', '[']);
                is_quoted && !opens_a_title(before)
            })
        })
}

/// Whether `before` ends with the call and the quote that open the title of a
/// test: `it("`, `describe.only('`.
fn opens_a_title(before: &str) -> bool {
    let mut chars = before.chars();
    chars.next_back();
    let Some(callee) = chars.as_str().trim_end().strip_suffix('(') else {
        return false;
    };
    let start = callee.rfind(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '.')));
    let callee = start.map_or(callee, |start| callee.get(start + 1..).unwrap_or_default());
    matches!(
        callee.split('.').next(),
        Some("describe" | "it" | "test" | "suite" | "context" | "specify")
    )
}

/// The argument of `expect(..).not.toBe(..)`, or of `expect(..).toBe(want)`
/// with no text recorded, as the test writes it.
fn unrecorded_expected(
    source: &str,
    code: &str,
    assertion: &TypeScriptAssertion,
) -> Option<String> {
    let start = usize::try_from(assertion.observed_start?).ok()?;
    let observed = assertion.observed_expression.as_deref()?;
    let end = start + observed.len();
    if source.get(start..end)? != observed {
        return None;
    }
    let after = code.get(end..)?;
    let open = after.find('(')?;
    let is_negated = after
        .get(..open)?
        .split('.')
        .any(|word| word.trim() == "not");
    let is_recorded =
        !assertion.has_dynamic_matcher_arg || assertion.dynamic_expected_text.is_some();
    if !is_negated && is_recorded {
        return None;
    }
    let mut depth = 0usize;
    let mut second = None;
    let close = after.get(open..)?.char_indices().find_map(|(at, c)| {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 1 => second = second.or(Some(at)),
            _ => {}
        }
        (depth == 0).then_some(at)
    })?;
    let argument = source.get(end + open + 1..end + open + close)?.trim();
    // `toBe(want,)` has one argument; `toBeCloseTo(want, 2)` is not read.
    let rest = second.map(|at| after.get(open + at + 1..open + close));
    if rest.is_some_and(|rest| rest.is_none_or(|rest| !rest.trim().is_empty())) {
        return None;
    }
    let argument = argument.trim_end_matches(',').trim_end();
    (!argument.is_empty()).then(|| argument.to_string())
}

/// The text the analysis read `file` as.
fn analyzed_source(root: &Path, file: &Path) -> Option<String> {
    crate::analysis::committed_source::read_source_bytes(root, file)
        .ok()
        .flatten()
        .and_then(super::super::decode_source_bytes)
        // Every place the analysis knows is a place in the text with `\n`.
        .map(super::super::normalize_crlf)
}

/// The text the analysis read the tests of `file` from: a small check helper
/// stands as its assertions in each test that calls it (#9636, #21474).
fn analyzed_test_source(root: &Path, file: &Path) -> Option<String> {
    let source = analyzed_source(root, file)?;
    let inlined = super::super::parse::parse_on_worker(file, &source, |file, text, allocator| {
        let kind = super::super::source_type_for(file);
        let parsed = oxc_parser::Parser::new(allocator, text, kind).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        super::super::helper_inline::inlined_source_without_helpers(&parsed.program.body, text)
    });
    Some(inlined.ok().flatten().unwrap_or(source))
}

/// The byte range of the one line of `source` that reads `text`.
fn sole_line(source: &str, text: &str) -> Option<Range<u32>> {
    let mut at = 0;
    let mut found = None;
    for line in source.split_inclusive('\n') {
        if line.trim() == text.trim() && found.replace(at..at + line.len()).is_some() {
            return None;
        }
        at += line.len();
    }
    let found = found?;
    Some(u32::try_from(found.start).ok()?..u32::try_from(found.end).ok()?)
}

/// The owner's file with the changed line, and with the old line in its
/// place.
fn owner_versions(
    line: usize,
    line_text: &str,
    old_line_text: &str,
    owner: &TypeScriptOwner,
    root: &Path,
    changed_paths: &[PathBuf],
) -> Option<OwnerVersions> {
    let new_source = analyzed_source(root, &owner.file)?;
    let mut start = 0;
    let mut current = None;
    for (at, text) in new_source.split_inclusive('\n').enumerate() {
        if at + 1 == line {
            current = Some(text.trim_end_matches(['\r', '\n']));
            break;
        }
        start += text.len();
    }
    let current = current?;
    let old = if current.trim() == line_text.trim() {
        old_line_text.trim_end_matches(['\r', '\n']).to_string()
    } else {
        // `if (n < 0) throw ..` is read as its `throw` alone when the edit
        // left the guard as it was (#20478).
        let (guard, after) = current.split_once(line_text.trim())?;
        if !guard.trim_start().starts_with("if") || !guard.trim_end().ends_with(')') {
            return None;
        }
        format!("{guard}{}{after}", old_line_text.trim())
    };
    let end = start + current.len();
    let old_source = format!(
        "{}{old}{}",
        new_source.get(..start)?,
        new_source.get(end..)?
    );
    let span = |length: usize| -> Option<Range<u32>> {
        Some(u32::try_from(start).ok()?..u32::try_from(start + length).ok()?)
    };
    Some(OwnerVersions {
        file: owner.file.clone(),
        name: owner.name.clone(),
        class: owner.class_name.clone(),
        old_line: span(old.len())?,
        new_line: span(current.len())?,
        old_source,
        new_source,
        before_edit: None,
        load: imported_file(
            root.to_path_buf(),
            &owner.file,
            changed_paths,
            Twins::SourceFirst,
        ),
    })
}

/// What an import gives when more than one file answers to it (`./k.js` beside
/// `./k.ts`). Runners differ in which one they load.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Twins {
    /// The TypeScript source, taken for the source of the other.
    SourceFirst,
    /// Nothing, for an answer that grants credit.
    Refused,
}

/// Finds the project file a relative import names, as the resolver of the
/// workspace does: the written file, its TypeScript twin, or an index file.
/// The old text of another file of the change is not known here, so an import
/// of one is not followed.
fn imported_file(root: PathBuf, owner: &Path, changed_paths: &[PathBuf], twins: Twins) -> Load {
    let known = !changed_paths.is_empty();
    let changed: Vec<String> = changed_paths
        .iter()
        .filter(|path| path.as_path() != owner)
        .map(|path| normalized_path(path))
        .collect();
    Box::new(move |importer, specifier| {
        let parts = resolve_relative_specifier(importer, specifier)?;
        let named: PathBuf = parts.iter().collect();
        let text = named.to_str()?;
        let mut candidates = vec![named.clone()];
        for (written, sources) in [
            (".js", &[".ts", ".tsx"][..]),
            (".jsx", &[".tsx"][..]),
            (".mjs", &[".mts"][..]),
            (".cjs", &[".cts"][..]),
        ] {
            if let Some(stem) = text.strip_suffix(written) {
                // The TypeScript source stands before its build output.
                candidates.splice(
                    0..0,
                    sources
                        .iter()
                        .map(|ending| PathBuf::from(format!("{stem}{ending}"))),
                );
            }
        }
        for ending in [".ts", ".tsx", ".js", ".jsx", ".mts", ".mjs", ".cts", ".cjs"] {
            candidates.push(PathBuf::from(format!("{text}{ending}")));
        }
        for ending in ["ts", "tsx", "js", "jsx"] {
            candidates.push(named.join(format!("index.{ending}")));
        }
        if twins == Twins::Refused
            && candidates
                .iter()
                .any(|file| changed.contains(&normalized_path(file)))
        {
            return None;
        }
        let mut found = candidates.into_iter().filter_map(|file| {
            if !matches!(
                file.extension()?.to_str()?,
                "ts" | "tsx" | "js" | "jsx" | "mts" | "mjs" | "cts" | "cjs"
            ) {
                return None;
            }
            if !known || changed.contains(&normalized_path(&file)) {
                return None;
            }
            let source = analyzed_source(&root, &file)?;
            Some((file, source))
        });
        let first = found.next()?;
        (twins == Twins::SourceFirst || found.next().is_none()).then_some(first)
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
fn a_string_that_can_read_a_member_is_told_from_a_title() {
    let named = |text: &str| {
        let sources = HashMap::from([(PathBuf::from("a.test.ts"), text.to_string())]);
        named_by_a_string("fee", &sources)
    };
    for text in [
        "expect(new C(3)).toHaveProperty(\"fee\", 5);",
        "expect(c).not.toHaveProperty('fee', 6);",
        "expect(c['fee']).toBe(5);",
        "const p = `fee`;",
        "expect(c).toHaveProperty('fee.top', 5);",
        "it.each([\"fee\"])(\"%s\", (p) => {});",
    ] {
        assert!(named(text), "{text}");
    }
    for text in [
        "describe(\"fee\", () => {});",
        "it.only('fee', () => {});",
        "it(\"asks the fee\", () => {});",
        "expect(c.fee()).toBe(5);",
        "expect(c[\"coffee\"]).toBe(5);",
    ] {
        assert!(!named(text), "{text}");
    }
}
