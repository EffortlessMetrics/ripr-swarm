//! Hands a credited finding to `version_run`: does any assertion give
//! another result on the old owner than on the new one?
//!
//! The reading only withdraws credit. It needs one replaced line inside a
//! plain function, every assertion of every oracle-eligible related test, no
//! owner call in test code that ripr did not extract, and test files that
//! leave the built-ins the reading used alone.

use super::super::{discovery::resolve_relative_specifier, paths::normalized_path};
use super::{
    OracleKind, OracleStrength, OwnerKind, Path, PathBuf, TsAliasMap, TypeScriptAssertion,
    TypeScriptOwner, TypeScriptRelatedCandidate,
    owner_mentions::{
        another_test_may_run_owner, expected_moves_with_owner, other_names_of_owner,
        owner_call_left_unread,
    },
    projected_read::{identifier_offsets, source_only_reads_global},
    ts_mask_literals_and_comments, ts_owner_call_names, unshadowed_owner_namespace_receivers,
};
use crate::analysis::language::typescript::version_run::{
    Load, Observed, ObservingFile, OwnerVersions, change_is_unseen,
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

/// How one test file names the owner, and the lines of its assertions whose
/// observed text a table row or a helper filled in.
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
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let versions = owner_versions(
        line.number,
        line.text,
        line.old_text.unwrap_or_default(),
        owner,
        root,
        changed_paths,
    )?;
    let mut files: Vec<ObservingFile> = Vec::new();
    let mut mentions: Vec<OwnerMentions<'_>> = Vec::new();
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let test = candidate.test;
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
                    .is_some_and(|text| !identifier_offsets(&text, &owner.name).is_empty())
            };
            // ripr records no expected side for a negated matcher.
            let negated = negated_expected(&analyzed_source(root, &test.file)?, assertion);
            if assertion.has_dynamic_matcher_arg && assertion.dynamic_expected_text.is_none()
                || moves(&assertion.expected_value_or_variant)
                || moves(&assertion.dynamic_expected_text)
                || moves(&negated)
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
                            .or_else(|| negated.clone())
                    })
                    .flatten(),
                computed: assertion
                    .dynamic_expected_text
                    .clone()
                    .or_else(|| negated.clone()),
                throws,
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
                .filter_map(|text| text.as_deref())
                .map(str::to_string)
                .chain(negated),
            );
            if assertion.observed_start.is_none() {
                named.lines.push(assertion.line);
            }
        }
    }
    let other_names = other_names_of_owner(owner, &versions.new_source);
    for (file, named) in files.iter().zip(&mut mentions) {
        named.names.extend(other_names.iter().map(String::as_str));
        let observed: Vec<&str> = file.observed.iter().map(|o| o.text.as_str()).collect();
        if owner_call_left_unread(&file.source, &named.names, &observed, &named.lines)
            || named
                .expected
                .iter()
                .any(|text| expected_moves_with_owner(&file.source, &named.names, text))
        {
            return None;
        }
    }
    let test_sources: Vec<String> = files.iter().map(|file| file.source.clone()).collect();
    let paths: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
    let unseen = change_is_unseen(versions, files)?;
    let judged: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
    if sources.is_some_and(|sources| another_test_may_run_owner(owner, &judged, sources)) {
        return None;
    }
    if unseen.globals.iter().any(|global| {
        test_sources
            .iter()
            .any(|source| !source_only_reads_global(source, global))
    }) {
        return None;
    }
    let (same, before, after) = if line.old_text.is_some() {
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
        "Every related assertion calls `{}` with inputs on which {same}{example}",
        owner.name
    ))
}

/// The argument of `expect(..).not.toBe(..)` as the test writes it.
fn negated_expected(source: &str, assertion: &TypeScriptAssertion) -> Option<String> {
    let start = usize::try_from(assertion.observed_start?).ok()?;
    let observed = assertion.observed_expression.as_deref()?;
    let end = start + observed.len();
    if source.get(start..end)? != observed {
        return None;
    }
    let code = ts_mask_literals_and_comments(source);
    let after = code.get(end..)?;
    let open = after.find('(')?;
    if !after
        .get(..open)?
        .split('.')
        .any(|word| word.trim() == "not")
    {
        return None;
    }
    let mut depth = 0usize;
    let close = after.get(open..)?.find(|c: char| {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0
    })?;
    let argument = source.get(end + open + 1..end + open + close)?.trim();
    (!argument.is_empty()).then(|| argument.to_string())
}

/// The text the analysis read `file` as.
fn analyzed_source(root: &Path, file: &Path) -> Option<String> {
    crate::analysis::committed_source::read_source_bytes(root, file)
        .ok()
        .flatten()
        .and_then(super::super::decode_source_bytes)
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
        load: imported_file(root.to_path_buf(), &owner.file, changed_paths),
    })
}

/// Finds the project file a relative import names, as the resolver of the
/// workspace does: the written file, its TypeScript twin, or an index file.
/// The old text of another file of the change is not known here, so an import
/// of one is not followed.
fn imported_file(root: PathBuf, owner: &Path, changed_paths: &[PathBuf]) -> Load {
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
        candidates.into_iter().find_map(|file| {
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
        })
    })
}
