//! Hands a credited finding to `version_run`: does any assertion give
//! another result on the old owner than on the new one?
//!
//! The reading only withdraws credit. It needs one replaced line inside a
//! plain function, every assertion of every oracle-eligible related test, no
//! owner call in test code that ripr did not extract, and test files that
//! leave the built-ins the reading used alone.
//! [`ts_call_tells_versions_apart`] asks the same of one written call.

use super::{
    OracleKind, OracleStrength, OwnerKind, Path, PathBuf, TsAliasMap, TypeScriptAssertion,
    TypeScriptOwner, TypeScriptRelatedCandidate, TypeScriptTest,
    owner_mentions::{
        Read, another_test_may_run_owner, calls_only_the_owner, expected_moves_with_owner,
        identifier_offsets, other_names_of_owner, owner_call_left_unread,
        owner_named_outside_reads,
    },
    ts_mask_literals_and_comments, ts_owner_call_names, unshadowed_owner_namespace_receivers,
};
use crate::analysis::language::typescript::runtime_skip::SKIPPED_IN_BODY;
use crate::analysis::language::typescript::version_run::{
    Observed, ObservingFile, OwnerVersions, ResultsAlike, ReturnsExpected, change_is_unseen,
    results_alike, results_differ, versions_that_return,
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
    let (files, judged) = observing_files(
        owner,
        candidates,
        alias_map,
        workspace_root,
        // Any other strong kind (a mock call, an error) is not a returned
        // value. A weaker assertion can still fail on one version alone, so
        // it is read as well.
        |assertion| {
            assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactValue | OracleKind::WholeObjectEquality
                )
        },
    )?;
    let unseen = change_is_unseen(versions, files)?;
    if !judged.settle(owner, &unseen.globals, sources, alias_map) {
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

/// What every oracle-eligible related test observes. `None` when an assertion
/// is not `readable`, expects something that can move with the edit, or when
/// test code of those files may run the owner unread.
pub(super) fn observing_files(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    readable: impl Fn(&TypeScriptAssertion) -> bool,
) -> Option<(Vec<ObservingFile>, JudgedFiles)> {
    let root = workspace_root?;
    let mut files: Vec<ObservingFile> = Vec::new();
    let mut mentions: Vec<OwnerMentions<'_>> = Vec::new();
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let test = candidate.test;
        for assertion in &test.assertions {
            if !readable(assertion) {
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
                        source: analyzed_source(root, &test.file)?,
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
    let other_names = other_names_of_owner(owner, &analyzed_source(root, &owner.file)?);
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
    let judged = JudgedFiles(
        files
            .iter()
            .zip(mentions)
            .map(|(file, named)| JudgedFile {
                path: file.path.clone(),
                source: file.source.clone(),
                observed: file
                    .observed
                    .iter()
                    .map(|observed| (observed.text.clone(), observed.start))
                    .collect(),
                receivers: file.receivers.clone(),
                lines: named.lines,
            })
            .collect(),
    );
    Some((files, judged))
}

/// What a reading judged: each test file, and the places it read there.
pub(super) struct JudgedFiles(Vec<JudgedFile>);

struct JudgedFile {
    path: PathBuf,
    source: String,
    observed: Vec<(String, Option<u32>)>,
    /// Names the owner's module is imported under as a whole.
    receivers: Vec<String>,
    lines: Vec<usize>,
}

impl JudgedFiles {
    /// Whether the reading stands on these places alone: no test file replaces
    /// a built-in it used, and no other test code may run the owner. Asked
    /// last, since it reads the whole workspace.
    pub(super) fn settle(
        &self,
        owner: &TypeScriptOwner,
        globals: &std::collections::BTreeSet<&'static str>,
        sources: Option<&HashMap<PathBuf, String>>,
        alias_map: Option<&TsAliasMap>,
    ) -> bool {
        let replaced = globals.iter().any(|global| {
            self.0
                .iter()
                .any(|file| !source_only_reads_global(&file.source, global))
        });
        let judged: Vec<(&Path, Vec<Read<'_>>)> = self
            .0
            .iter()
            .map(|file| {
                let observed = file.observed.iter();
                let observed = observed.map(|(text, start)| (text.as_str(), *start));
                (file.path.as_path(), places(observed, &file.lines))
            })
            .collect();
        !replaced
            && !sources.is_some_and(|sources| {
                another_test_may_run_owner(owner, &judged, sources, alias_map)
            })
    }

    /// Whether every test file names the owner only in the places the reading
    /// ran, imports aside. A bare call, an unread `const` or a hook runs the
    /// owner too, and an error there fails its test.
    pub(super) fn every_use_is_read(
        &self,
        owner: &TypeScriptOwner,
        sources: Option<&HashMap<PathBuf, String>>,
        alias_map: Option<&TsAliasMap>,
    ) -> bool {
        let judged: Vec<(&Path, Vec<Read<'_>>, &[String])> = self
            .0
            .iter()
            .map(|file| {
                let observed = file.observed.iter();
                let observed = observed.map(|(text, start)| (text.as_str(), *start));
                let reads = places(observed, &file.lines);
                (file.path.as_path(), reads, file.receivers.as_slice())
            })
            .collect();
        sources
            .is_some_and(|sources| !owner_named_outside_reads(owner, &judged, sources, alias_map))
    }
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
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
) -> bool {
    ts_use_beside_may_notice(owner, candidates, &[], sources, alias_map)
}

/// [`ts_another_use_may_notice`], beside the uses that a reading accounted
/// for: each file with their text and place.
pub(in super::super) fn ts_use_beside_may_notice(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    accounted: &[(PathBuf, Vec<(String, usize)>)],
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
            && let Some(start) = offset_from_line(source, test.file_body(), test.line)
        {
            all.push(Read {
                text: test.file_body(),
                start: Some(start),
                line: test.line,
            });
        }
    }
    for (path, uses) in accounted {
        if let Some((_, all)) = judged.iter_mut().find(|(judged, _)| *judged == path) {
            all.extend(uses.iter().map(|(text, start)| Read {
                text,
                start: Some(*start),
                // Only read where the place is not known.
                line: 1,
            }));
        }
    }
    another_test_may_run_owner(owner, &judged, sources, alias_map)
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
pub(super) fn analyzed_source(root: &Path, file: &Path) -> Option<String> {
    crate::analysis::committed_source::read_source_bytes(root, file)
        .ok()
        .flatten()
        .and_then(super::super::decode_source_bytes)
        // Every place the analysis knows is a place in the text with `\n`.
        .map(super::super::normalize_crlf)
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
