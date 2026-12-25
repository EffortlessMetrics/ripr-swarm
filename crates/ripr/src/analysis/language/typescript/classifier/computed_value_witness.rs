//! Hands an uncredited finding to `version_run::witness`: does an exact
//! assertion pass on one version of the changed owner and fail on the other
//! (#21049)?
//!
//! This reads what the text rules cannot: the changed line compares or uses a
//! local the owner computes, so no argument of a test call stands next to it.
//! It needs one replaced line in the whole file, inside a plain function that
//! the test file imports, an exact matcher with a literal expected side, and
//! test files that leave the built-ins the reading used alone.

use super::projected_read::source_only_reads_global;
use super::unseen_change::{CONTENT_MATCHERS, analyzed_source, owner_versions};
use super::*;
use crate::analysis::language::typescript::deleted_lines::DeletedStatement;
use crate::analysis::language::typescript::related_tests::candidate_reached_entries;
use crate::analysis::language::typescript::version_run::{
    Observed, ObservingFile, OwnerVersions, Pin, PinnedFile, Witness, change_is_witnessed,
};
use std::collections::BTreeMap;

/// The change to look for.
pub(super) struct Edit<'a> {
    /// The replaced line: its number, its text and the old text.
    pub(super) replaced: (usize, &'a str, Option<&'a str>),
    /// Set for a deleted statement instead of a replaced line.
    pub(super) deleted: Option<&'a DeletedStatement>,
    /// Whether the owner may run a loop.
    pub(super) loops: bool,
}

/// How the tests' names lead to the owner.
#[derive(Clone, Copy)]
pub(super) struct Names<'a> {
    pub(super) reexport_index: &'a ReExportIndex,
    pub(super) alias_map: Option<&'a TsAliasMap>,
    pub(super) workspace_root: Option<&'a Path>,
}

/// The sentence for a change that a related assertion tells apart: one that
/// calls the owner, or else one that calls an exported function of the same
/// file that runs it.
pub(super) fn ts_computed_value_witness(
    edit: &Edit<'_>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    names: Names<'_>,
) -> Option<String> {
    let root = names.workspace_root?;
    if let (OwnerKind::Method, Some(class)) = (owner.owner_kind, owner.class_name.as_deref()) {
        let own = candidates.iter().filter(|candidate| {
            candidate.relation.uses_oracle()
                && imports_only_from_the_owner(
                    candidate.test,
                    class,
                    owner,
                    names.alias_map,
                    names.workspace_root,
                )
        });
        return witness_among(edit, owner, None, own, names, root);
    }
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction | OwnerKind::ModuleFunction
    ) {
        return None;
    }
    let own = candidates.iter().filter(|candidate| {
        calls_the_owner_itself(candidate, owner, names.alias_map, names.workspace_root)
    });
    if let Some(sentence) = witness_among(edit, owner, None, own, names, root) {
        return Some(sentence);
    }
    let mut entries: BTreeMap<&str, Vec<&TypeScriptRelatedCandidate<'_>>> = BTreeMap::new();
    for candidate in candidates {
        for entry in called_entries(candidate, owner, names) {
            entries.entry(entry).or_default().push(candidate);
        }
    }
    entries.into_iter().find_map(|(entry, candidates)| {
        witness_among(
            edit,
            owner,
            Some(entry),
            candidates.into_iter(),
            names,
            root,
        )
    })
}

fn witness_among<'c, 't: 'c>(
    edit: &Edit<'_>,
    owner: &TypeScriptOwner,
    entry: Option<&str>,
    candidates: impl Iterator<Item = &'c TypeScriptRelatedCandidate<'t>>,
    names: Names<'_>,
    root: &Path,
) -> Option<String> {
    let mut files: Vec<PinnedFile> = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        let pins: Vec<Pin> = test.assertions.iter().filter_map(pin).collect();
        if pins.is_empty() {
            continue;
        }
        match files.iter_mut().find(|file| file.file.path == test.file) {
            Some(file) => file.pins.extend(pins),
            None => files.push(PinnedFile {
                file: ObservingFile {
                    path: test.file.clone(),
                    source: analyzed_source(root, &test.file)?,
                    receivers: match entry {
                        None => unshadowed_owner_namespace_receivers(
                            test,
                            owner,
                            names.alias_map,
                            names.workspace_root,
                        ),
                        Some(_) => Vec::new(),
                    },
                    observed: Vec::new(),
                },
                pins,
            }),
        }
    }
    if files.is_empty() {
        return None;
    }
    let sources: Vec<(PathBuf, String)> = files
        .iter()
        .map(|file| (file.file.path.clone(), file.file.source.clone()))
        .collect();
    let through = |versions: OwnerVersions| OwnerVersions {
        // A method runs on an object the test makes from its class.
        name: owner.class_name.clone().unwrap_or(versions.name),
        entry: entry.map(str::to_string),
        ..versions
    };
    let versions = match edit.deleted {
        Some(statement) => {
            // The statement itself has to matter, and so does the edit.
            let whole = through(versions_around_deletion(statement, owner, root, false)?);
            change_is_witnessed(whole, files.clone(), edit.loops)?;
            versions_around_deletion(statement, owner, root, true)?
        }
        None => {
            let (line, text, old_text) = edit.replaced;
            owner_versions(line, text, old_text?, owner, root)?
        }
    };
    let Witness {
        path,
        line: asserted,
        results,
        globals,
    } = change_is_witnessed(through(versions), files, edit.loops)?;
    if globals.iter().any(|global| {
        sources
            .iter()
            .any(|(_, source)| !source_only_reads_global(source, global))
    }) {
        return None;
    }
    let results = match results {
        Some((before, after)) => {
            format!(": {before} with the old line and {after} with the new one")
        }
        None => String::new(),
    };
    Some(format!(
        "The exact assertion at {}:{asserted} tells the two versions of `{}` apart{through}{results}.",
        normalized_path(&path),
        owner.name,
        through = entry.map_or_else(String::new, |entry| format!(" through `{entry}`")),
    ))
}

/// The old owner beside the new one or, with `alone`, beside the old owner
/// without the deleted statement.
fn versions_around_deletion(
    statement: &DeletedStatement,
    owner: &TypeScriptOwner,
    root: &Path,
    alone: bool,
) -> Option<OwnerVersions> {
    let old_source = statement.old_source.as_deref()?;
    let row = old_source
        .split_inclusive('\n')
        .nth(statement.line.checked_sub(1)?)?;
    let start = row.as_ptr() as usize - old_source.as_ptr() as usize;
    let end = start + row.trim_end_matches(['\r', '\n']).len();
    let new_source = if alone {
        let end = statement_end(&owner.file, old_source, start..end)?;
        format!("{}{}", &old_source[..start], &old_source[end..])
    } else {
        analyzed_source(root, &owner.file)?
    };
    // The owner is found by its name; the deleted row stands in the old one.
    Some(OwnerVersions {
        file: owner.file.clone(),
        name: owner.name.clone(),
        entry: None,
        old_line: u32::try_from(start).ok()?..u32::try_from(end).ok()?,
        new_line: 0..u32::MAX,
        old_source: old_source.to_string(),
        new_source,
    })
}

/// The end of the statement that starts on `row` and may go on below it, or
/// the end of the row.
fn statement_end(file: &Path, source: &str, row: std::ops::Range<usize>) -> Option<usize> {
    struct Ends {
        row: std::ops::Range<usize>,
        end: usize,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Ends {
        fn visit_expression_statement(
            &mut self,
            statement: &oxc_ast::ast::ExpressionStatement<'a>,
        ) {
            let span = statement.span;
            if self.row.contains(&(span.start as usize)) {
                self.end = self.end.max(span.end as usize);
            }
            oxc_ast_visit::walk::walk_expression_statement(self, statement);
        }
    }
    parse_on_worker(file, source, move |path, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(path)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut ends = Ends { end: row.end, row };
        oxc_ast_visit::Visit::visit_program(&mut ends, &parsed.program);
        Some(ends.end)
    })
    .ok()
    .flatten()
}

/// Whether the names the evaluator binds to the owner are the owner's own:
/// the test calls it directly, and each import under its name comes from its
/// module or through a followed re-export.
fn calls_the_owner_itself(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let followed = match candidate.relation {
        TypeScriptRelationKind::ReExportChainFollowed => true,
        TypeScriptRelationKind::DirectOwnerCall
        | TypeScriptRelationKind::ImportAliasOwnerCall
        | TypeScriptRelationKind::ImportedOwnerCall => false,
        _ => return false,
    };
    let test = candidate.test;
    test.imports_in_file.iter().all(|import| {
        let named = import.imported.as_deref();
        let by_name = named == Some(owner.name.as_str());
        let by_default = named == Some("default") && import.local == owner.name;
        if import.namespace || !by_name && !by_default {
            return true;
        }
        (by_name || owner.exported_as_default)
            && (followed
                || import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    alias_map,
                    workspace_root,
                ))
    })
}

/// The exported functions of the owner's file, under their own names, that
/// `candidate` calls and that run the owner.
fn called_entries<'o>(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &'o TypeScriptOwner,
    names: Names<'_>,
) -> Vec<&'o str> {
    if candidate.relation != TypeScriptRelationKind::ModuleEntryCall {
        return Vec::new();
    }
    let test = candidate.test;
    candidate_reached_entries(
        candidate,
        owner,
        names.reexport_index,
        names.alias_map,
        names.workspace_root,
    )
    .into_iter()
    .filter(|entry| {
        entry.cross_module.is_none()
            && entry.class_member.is_none()
            && entry.decorated.is_none()
            && entry.exported_class.is_none()
            && entry.object_property.is_none()
            && !entry.exported_as_default
            && !entry.commonjs_whole
            && !entry.instance_factory
    })
    .map(|entry| entry.name.as_str())
    .filter(|entry| {
        imports_only_from_the_owner(test, entry, owner, names.alias_map, names.workspace_root)
    })
    .collect()
}

/// Whether every import of `name` is the one of the owner's file. A default
/// import under the name is something else.
pub(super) fn imports_only_from_the_owner(
    test: &TypeScriptTest,
    name: &str,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    test.imports_in_file.iter().all(|import| {
        let named = import.imported.as_deref();
        if named == Some("default") && import.local == name {
            return false;
        }
        named != Some(name)
            || import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
    })
}

/// Whether the assertion is that a callback throws. The reader looks at the
/// written call again, so this only picks the candidates.
pub(super) fn asserts_a_throw(assertion: &TypeScriptAssertion) -> bool {
    matches!(
        assertion.matcher.as_str(),
        "toThrow" | "toThrowError" | "throws"
    ) && assertion.observed_start.is_some()
}

/// An exact assertion on a value, with a literal expected side, or one that a
/// callback throws.
fn pin(assertion: &TypeScriptAssertion) -> Option<Pin> {
    if asserts_a_throw(assertion) {
        return Some(Pin {
            observed: Observed {
                text: assertion.observed_expression.clone()?,
                start: assertion.observed_start,
                by_content: false,
            },
            expected: None,
            line: assertion.line,
        });
    }
    let by_content = CONTENT_MATCHERS.contains(&assertion.matcher.as_str());
    let exact = matches!(
        assertion.matcher.as_str(),
        "toBe"
            | "toEqual"
            | "toStrictEqual"
            | "strictEqual"
            | "deepEqual"
            | "deepStrictEqual"
            | "equal"
            | "is"
    );
    if !exact
        || assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
        || !matches!(
            assertion.oracle_kind,
            OracleKind::ExactValue | OracleKind::WholeObjectEquality
        )
        || assertion.mock_payload.is_some()
        || assertion.error_payload.is_some()
    {
        return None;
    }
    Some(Pin {
        observed: Observed {
            text: assertion.observed_expression.clone()?,
            start: assertion.observed_start,
            by_content,
        },
        // `undefined`, a sum or a template is no literal to the extractor. The
        // reader evaluates it with no name in scope, so a name ends there.
        expected: Some(
            assertion
                .expected_value_or_variant
                .clone()
                .or_else(|| assertion.dynamic_expected_text.clone())?,
        ),
        line: assertion.line,
    })
}
