//! Hands a credited finding to `version_run`: does any assertion give
//! another result on the old owner than on the new one?
//!
//! The reading only withdraws credit. It needs one replaced line inside a
//! plain function, every assertion of every oracle-eligible related test, no
//! owner call in test code that ripr did not extract, and test files that
//! leave the built-ins the reading used alone.
//! [`ts_call_tells_versions_apart`] asks the same of one written call.

use super::{
    OracleKind, OracleStrength, OwnerKind, Path, PathBuf, PinFacts, TsAliasMap, TypeScriptOwner,
    TypeScriptRelatedCandidate, TypeScriptTest,
    owner_mentions::{
        JudgedFile, Read, another_test_may_run_owner, calls_only_the_owner,
        expected_moves_with_owner, identifier_offsets, other_names_of_owner,
        owner_call_left_unread, without_skipped_tests,
    },
    ts_mask_literals_and_comments, ts_owner_call_names, unshadowed_owner_namespace_receivers,
};
use crate::analysis::language::typescript::effect_on_argument::FieldWrite;
use crate::analysis::language::typescript::runtime_skip::SKIPPED_IN_BODY;
use crate::analysis::language::typescript::version_run::{
    Observed, ObservingFile, OwnerVersions, ResultsAlike, ReturnsExpected, change_is_unseen,
    results_alike, results_differ, versions_that_return,
};
use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
};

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

pub(in super::super) fn compares_content(matcher: &str) -> bool {
    CONTENT_MATCHERS.contains(&matcher)
}

/// How one test file names the owner, and the 1-based line of each of its
/// observed expressions.
#[derive(Default)]
struct OwnerMentions<'a> {
    names: Vec<&'a str>,
    expected: Vec<&'a str>,
    lines: Vec<usize>,
}

/// One replaced line of the owner's file.
pub(super) struct ReplacedLine<'a> {
    pub(super) number: usize,
    pub(super) text: &'a str,
    pub(super) old_text: Option<&'a str>,
}

/// The sentence for a change that no related assertion can see.
pub(super) fn ts_change_unseen_by_tested_inputs(
    line: &ReplacedLine<'_>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: Option<&HashMap<PathBuf, String>>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    let root = workspace_root?;
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let versions = owner_versions(line.number, line.text, line.old_text?, owner, root)?;
    let mut files: Vec<ObservingFile> = Vec::new();
    let mut mentions: Vec<OwnerMentions<'_>> = Vec::new();
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let test = candidate.test;
        for assertion in &test.assertions {
            // Any other strong kind (a mock call, an error) is not a returned
            // value. A weaker assertion can still fail on one version alone,
            // so it is read as well.
            if assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                && !matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactValue | OracleKind::WholeObjectEquality
                )
            {
                return None;
            }
            // An expected side that is not written down can move with the
            // edit.
            let moves = |text: &Option<String>| {
                text.as_deref()
                    .map(ts_mask_literals_and_comments)
                    .is_some_and(|text| !identifier_offsets(&text, &owner.name).is_empty())
            };
            if assertion.has_dynamic_matcher_arg
                || moves(&assertion.expected_value_or_variant)
                || moves(&assertion.dynamic_expected_text)
            {
                return None;
            }
            let observed = Observed {
                text: assertion.observed_expression.clone()?,
                start: assertion.observed_start,
                by_content: compares_content(&assertion.matcher),
            };
            match files.iter_mut().find(|file| file.path == test.file) {
                Some(file) => file.observed.push(observed),
                None => {
                    files.push(ObservingFile {
                        path: test.file.clone(),
                        source: analyzed_test_source(root, &test.file)?,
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
            if let Some(file) = files.get_mut(at)
                && let Some(last) = file.observed.last_mut()
                && last.start.is_none()
            {
                last.start = place_on_line(&file.source, assertion.line, &last.text);
            }
            let named = mentions.get_mut(at)?;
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
                .filter_map(|text| text.as_deref()),
            );
            named.lines.push(assertion.line);
        }
    }
    let other_names = other_names_of_owner(owner, &versions.new_source);
    for (file, named) in files.iter().zip(&mut mentions) {
        named.names.extend(other_names.iter().map(String::as_str));
        if owner_call_left_unread(
            &file.source,
            &owner.name,
            &named.names,
            &reads(&file.observed, &named.lines),
        ) || expected_moves_with_owner(&file.source, &named.names, &named.expected)
        {
            return None;
        }
    }
    let test_sources: Vec<String> = files.iter().map(|file| file.source.clone()).collect();
    let mut judged = Vec::new();
    for file in &files {
        let observed = file.observed.iter().map(|o| (o.text.clone(), o.start));
        judged.push((
            file.path.clone(),
            file.source.clone(),
            observed.collect::<Vec<_>>(),
        ));
    }
    let unseen = change_is_unseen(versions, files)?;
    let judged: Vec<JudgedFile<'_>> = judged
        .iter()
        .zip(&mentions)
        .map(|((path, source, observed), named)| {
            let observed = observed.iter().map(|(text, start)| (text.as_str(), *start));
            JudgedFile {
                path,
                source: Some(source),
                reads: places(observed, &named.lines),
            }
        })
        .collect();
    let tells_apart =
        |arguments: &[String]| ts_call_tells_versions_apart(line, owner, arguments, workspace_root);
    if sources.is_some_and(|sources| {
        another_test_may_run_owner(owner, &judged, sources, alias_map, &tells_apart)
    }) {
        return None;
    }
    if unseen.globals.iter().any(|global| {
        test_sources
            .iter()
            .any(|source| !source_only_reads_global(source, global))
    }) {
        return None;
    }
    let example = match unseen.example {
        Some(example) => format!(
            " For example, `{}` gives `{}` before the change and `{}` after it.",
            example.call, example.before, example.after
        ),
        None => String::new(),
    };
    Some(format!(
        "Every related assertion calls `{}` with inputs on which the old and the changed code return the same value, so it passes on both versions. Add an input on which the two versions differ.{example}",
        owner.name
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

/// When two calls of `owner` with these written arguments pass as equal on
/// both versions. The changed line comes with its number and its old text.
/// `None` when a call may fail, or is not read to the end.
pub(in super::super) fn ts_results_alike(
    (number, text, old): (usize, &str, &str),
    owner: &TypeScriptOwner,
    arguments: &[String],
    workspace_root: Option<&Path>,
) -> Option<ResultsAlike> {
    let versions = owner_versions(number, text, old, owner, workspace_root?)?;
    results_alike(versions, arguments)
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

/// The assertions that compare a field which the changed line sets on an
/// argument, and pass on the new version alone (#23299).
pub(super) fn ts_argument_field_pins(
    line: &ReplacedLine<'_>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> PinFacts {
    let mut facts = PinFacts::default();
    // `o.b = 3` names a parameter in front of a member.
    let names_a_field = owner
        .params
        .iter()
        .any(|name| line.text.contains(&format!("{name}.")));
    if !names_a_field {
        return facts;
    }
    let Some(write) = called_versions(line, owner, workspace_root)
        .and_then(|versions| FieldWrite::read(&versions))
    else {
        return facts;
    };
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        for assertion in &candidate.test.assertions {
            if write.is_pinned_by(candidate.test, assertion, &names) {
                facts.credit(&candidate.test.file, assertion);
            }
        }
    }
    facts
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
        let is_plain = call
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '.');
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
    line: &ReplacedLine<'_>,
    workspace_root: Option<&Path>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
) -> bool {
    ts_use_beside_may_notice(owner, candidates, &[], sources, alias_map, &|arguments| {
        ts_call_tells_versions_apart(line, owner, arguments, workspace_root)
    })
}

/// [`ts_another_use_may_notice`], beside the uses that a reading accounted
/// for: each file with their text and place. `tells_apart` says whether the
/// two versions differ on a call's arguments, where that can be read.
pub(in super::super) fn ts_use_beside_may_notice(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    accounted: &[(PathBuf, Vec<(String, usize)>)],
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    tells_apart: &dyn Fn(&[String]) -> Option<bool>,
) -> bool {
    // The places in `accounted` point into the text as it is written.
    let inlined: HashMap<&Path, String> = match accounted {
        [] => (candidates.iter())
            .map(|candidate| candidate.test.file.as_path())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|file| {
                let written = sources.get(file)?;
                let text = with_helpers_inlined(file, written.clone());
                (text != *written).then_some((file, text))
            })
            .collect(),
        _ => HashMap::new(),
    };
    let mut judged: Vec<JudgedFile<'_>> = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        let reads = test.assertions.iter().filter_map(|assertion| {
            Some(Read {
                text: assertion.observed_expression.as_deref()?,
                start: assertion.observed_start.map(|start| start as usize),
                line: assertion.line,
            })
        });
        match judged.iter_mut().find(|file| file.path == test.file) {
            Some(file) => file.reads.extend(reads),
            None => judged.push(JudgedFile {
                path: &test.file,
                source: inlined.get(test.file.as_path()).map(String::as_str),
                reads: reads.collect(),
            }),
        }
        // `f(0); expect("a").toBe("a")` passes whatever `f` returns.
        let source = inlined.get(test.file.as_path());
        if let Some(source) = source.or_else(|| sources.get(&test.file))
            && (checks_nothing(test, &owner.name) || skips_itself(test, source))
            && let Some(file) = judged.iter_mut().find(|file| file.path == test.file)
            && let Some(start) = offset_from_line(source, test.file_body(), test.line)
        {
            file.reads.push(Read {
                text: test.file_body(),
                start: Some(start),
                line: test.line,
            });
        }
    }
    for (path, uses) in accounted {
        if let Some(file) = judged.iter_mut().find(|file| file.path == path) {
            file.reads.extend(uses.iter().map(|(text, start)| Read {
                text,
                start: Some(*start),
                // Only read where the place is not known.
                line: 1,
            }));
        }
    }
    another_test_may_run_owner(owner, &judged, sources, alias_map, tells_apart)
}

fn reads<'a>(observed: &'a [Observed], lines: &[usize]) -> Vec<Read<'a>> {
    places(observed.iter().map(|o| (o.text.as_str(), o.start)), lines)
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
        })
        .collect()
}

/// The text the analysis read `file` as.
fn analyzed_source(root: &Path, file: &Path) -> Option<String> {
    super::super::read_judged_source(root, file)
        // Every place the analysis knows is a place in the text with `\n`.
        .map(super::super::normalize_crlf)
}

/// The text the analysis read the tests of `file` from: a small check helper
/// stands as its assertions in each test that calls it (#9636, #21474).
fn analyzed_test_source(root: &Path, file: &Path) -> Option<String> {
    Some(with_helpers_inlined(file, analyzed_source(root, file)?))
}

/// `source` as the tests are read from it. A call in a skipped test never runs,
/// so it does not keep the helper standing beside its assertions.
fn with_helpers_inlined(file: &Path, source: String) -> String {
    if !super::super::named_helper::may_declare_helper(&source) {
        return source;
    }
    let source = without_skipped_tests(&source).into_owned();
    super::super::tests_extract::source_with_helpers_inlined(file, source)
}

/// Where `text` stands on the 1-based `line` of `source`, when it stands there
/// once. An assertion moved out of a helper has a line but no place of its own.
fn place_on_line(source: &str, line: usize, text: &str) -> Option<u32> {
    let mut lines = source.split_inclusive('\n');
    let before: usize = (lines.by_ref().take(line.checked_sub(1)?).map(str::len)).sum();
    let mut found = lines.next()?.match_indices(text);
    match (found.next(), found.next()) {
        (Some((at, _)), None) => u32::try_from(before + at).ok(),
        _ => None,
    }
}

/// The owner's file with the changed line, and with the old line in its
/// place.
fn owner_versions(
    line: usize,
    line_text: &str,
    old_line_text: &str,
    owner: &TypeScriptOwner,
    root: &Path,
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
    if current.trim() != line_text.trim() {
        return None;
    }
    let end = start + current.len();
    let old = old_line_text.trim_end_matches(['\r', '\n']);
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
        old_line: span(old.len())?,
        new_line: span(current.len())?,
        old_source,
        new_source,
    })
}
