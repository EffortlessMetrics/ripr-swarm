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
    computed_value_witness::imports_only_from_the_owner,
    owner_mentions::{
        Given, HandedOn, Read, another_test_may_run_owner, calls_only_the_owner,
        expected_moves_with_owner, identifier_offsets, other_names_of_owner,
        owner_call_left_unread,
    },
    ts_mask_keeping_byte_offsets, ts_mask_literals_and_comments, ts_owner_call_names,
    unshadowed_owner_namespace_receivers,
};
use crate::analysis::language::typescript::related_tests::default_import_locals;
use crate::analysis::language::typescript::runtime_skip::SKIPPED_IN_BODY;
use crate::analysis::language::typescript::version_run::{
    Observed, ObservingFile, OwnerVersions, ReturnsExpected, change_is_unseen, results_differ,
    versions_that_return,
};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    ops::Range,
};

/// Matchers that compare arrays and objects by content, so equal content on
/// both versions is the same outcome.
pub(super) const CONTENT_MATCHERS: [&str; 8] = [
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
    let changed = owner;
    let class = changed_class(owner);
    let owner = class.as_ref().unwrap_or(owner);
    if class.is_none()
        && !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction | OwnerKind::ModuleFunction
        )
    {
        return None;
    }
    let versions = owner_versions(line.number, line.text, line.old_text?, owner, root)?;
    let source = versions.new_source.clone();
    let mut files: Vec<ObservingFile> = Vec::new();
    let mut mentions: Vec<OwnerMentions<'_>> = Vec::new();
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let test = candidate.test;
        if class.is_some()
            && !imports_only_from_the_owner(test, &owner.name, changed, alias_map, workspace_root)
        {
            return None;
        }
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
                by_content: CONTENT_MATCHERS.contains(&assertion.matcher.as_str()),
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
                        defaults: default_import_locals(
                            test,
                            owner,
                            alias_map,
                            workspace_root,
                            true,
                        )
                        .into_iter()
                        .map(String::from)
                        .collect(),
                        observed: vec![observed],
                    });
                    mentions.push(OwnerMentions::default());
                }
            }
            let at = files.iter().position(|file| file.path == test.file)?;
            let named = mentions.get_mut(at)?;
            // A method is reached through its object, so the name to follow is
            // the class.
            if class.is_none() {
                named.names.extend(ts_owner_call_names(
                    candidate,
                    owner,
                    alias_map,
                    workspace_root,
                ));
            }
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
    let other_names = other_names_of_owner(owner, &source);
    for (file, named) in files.iter().zip(&mut mentions) {
        named
            .names
            .extend(class.as_ref().map(|class| class.name.as_str()));
        named.names.extend(other_names.iter().map(String::as_str));
        // What else a test does with an object is known once it has run.
        if class.is_none()
            && owner_call_left_unread(
                &file.source,
                &named.names,
                &reads(&file.observed, &named.lines),
            )
            || expected_moves_with_owner(&file.source, &named.names, &named.expected)
        {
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
    let mut judged: Vec<(&Path, Vec<Read<'_>>)> = judged
        .iter()
        .zip(&mentions)
        .map(|((path, observed), named)| {
            let observed = observed.iter().map(|(text, start)| (text.as_str(), *start));
            (path.as_path(), places(observed, &named.lines))
        })
        .collect();
    if class.is_some() {
        // Another name in the file could hand out an object of the class.
        let named = identifier_offsets(&ts_mask_keeping_byte_offsets(&source), &owner.name);
        if !named.iter().all(|at| unseen.class.contains(at)) {
            return None;
        }
        for (((_, reads), named), (source, through)) in judged
            .iter_mut()
            .zip(&mentions)
            .zip(test_sources.iter().zip(&unseen.read))
        {
            reads.extend(through.spans.iter().filter_map(|span| {
                Some(Read {
                    text: source.get(span.clone())?,
                    start: Some(span.start),
                    line: 1,
                })
            }));
            let mut names = named.names.clone();
            names.extend(through.shared.iter().map(String::as_str));
            if owner_call_left_unread(source, &names, reads) {
                return None;
            }
        }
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
    let example = match unseen.example {
        Some(example) => {
            let given = example.given.map(|(old, new)| {
                format!(", when the test starts from `{new}` instead of `{old}`,")
            });
            format!(
                " For example, `{}`{} gives `{}` before the change and `{}` after it.",
                example.call,
                given.unwrap_or_default(),
                example.before,
                example.after
            )
        }
        None => String::new(),
    };
    Some(format!(
        "Every related assertion calls `{}` with inputs on which the old and the changed code return the same value, so it passes on both versions. Add an input on which the two versions differ.{example}",
        unseen.called.as_deref().unwrap_or(&changed.name)
    ))
}

/// The class of a changed method, as the owner the tests name.
fn changed_class(owner: &TypeScriptOwner) -> Option<TypeScriptOwner> {
    let class = owner.class_name.clone()?;
    matches!(owner.owner_kind, OwnerKind::Method).then(|| TypeScriptOwner {
        name: class,
        ..owner.clone()
    })
}

/// Whether `text` leaves the built-in `name` alone: it calls it or reads its
/// members, and never writes, rebinds or names it in a string.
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

/// Finds the assertions that cannot see the owner (#22766): neither side
/// names the owner, a caller of it or another name the test file has for it.
/// One can still read a local that holds a result, so a reading that passes
/// some over must ask [`ts_another_use_may_notice`] afterwards.
pub(super) struct Unrelated<'a> {
    owner: &'a TypeScriptOwner,
    sources: Option<&'a HashMap<PathBuf, String>>,
    alias_map: Option<&'a TsAliasMap>,
    handed: OnceCell<Option<HandedOn<'a>>>,
    /// The names each test file has for the owner and its callers; `None`
    /// when they are not known.
    given: RefCell<HashMap<PathBuf, Option<Vec<String>>>>,
    passed_over: RefCell<Vec<*const TypeScriptAssertion>>,
}

impl<'a> Unrelated<'a> {
    pub(super) fn new(
        owner: &'a TypeScriptOwner,
        sources: Option<&'a HashMap<PathBuf, String>>,
        alias_map: Option<&'a TsAliasMap>,
    ) -> Self {
        Self {
            owner,
            sources,
            alias_map,
            handed: OnceCell::new(),
            given: RefCell::default(),
            passed_over: RefCell::default(),
        }
    }

    /// Whether `assertion` can be passed over; it is then remembered.
    pub(super) fn passes_over(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        names: &[&str],
    ) -> bool {
        let Some(sources) = self.sources else {
            return false;
        };
        let (Some(observed), Some(source)) = (
            assertion.observed_expression.as_deref(),
            sources.get(&test.file),
        ) else {
            return false;
        };
        let mut files = self.given.borrow_mut();
        let given = files.entry(test.file.clone()).or_insert_with(|| {
            let handed = self
                .handed
                .get_or_init(|| HandedOn::read(self.owner, sources, self.alias_map));
            match handed.as_ref()?.given_to(&test.file, source) {
                Given::Names(names) => Some(names.into_iter().collect()),
                Given::Unread => None,
            }
        });
        let Some(given) = given else {
            return false;
        };
        let sides = [
            Some(observed),
            assertion.expected_value_or_variant.as_deref(),
            assertion.dynamic_expected_text.as_deref(),
        ];
        // The raw text, so that `m["f"](1)` counts as well.
        let sees = |text: &str| {
            names
                .iter()
                .copied()
                .chain(given.iter().map(String::as_str))
                .any(|name| !identifier_offsets(text, name).is_empty())
                // `m[key](1)` and `Object.values(m)` can reach any export.
                || test.imports_in_file.iter().filter(|it| it.namespace).any(|it| {
                    identifier_offsets(text, &it.local).into_iter().any(|at| {
                        !text
                            .get(at + it.local.len()..)
                            .is_some_and(|after| after.trim_start().starts_with('.'))
                    })
                })
        };
        if sides.into_iter().flatten().any(sees) {
            return false;
        }
        self.passed_over.borrow_mut().push(assertion);
        true
    }

    pub(super) fn passed_over_any(&self) -> bool {
        !self.passed_over.borrow().is_empty()
    }
}

/// Whether a test may run the owner outside the assertions of `candidates`.
/// A reading that judged those assertions alone, the `unrelated` ones aside,
/// then has no answer.
pub(super) fn ts_another_use_may_notice(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    unrelated: &Unrelated<'_>,
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
) -> bool {
    let mut judged: Vec<(&Path, Vec<Read<'_>>)> = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        let passed_over = unrelated.passed_over.borrow();
        let judged_here = test
            .assertions
            .iter()
            .filter(|assertion| !passed_over.contains(&std::ptr::from_ref(*assertion)));
        let reads = judged_here.filter_map(|assertion| {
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
            && let Some(start) = offset_from_line(source, &test.body_text, test.line)
        {
            all.push(Read {
                text: &test.body_text,
                start: Some(start),
                line: test.line,
            });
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
pub(super) fn owner_versions(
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
