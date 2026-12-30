//! Hands an uncredited finding to `version_run::witness`: does an exact
//! assertion pass on one version of the changed owner and fail on the other
//! (#21049)?
//!
//! This reads what the text rules cannot: the changed line compares or uses a
//! local the owner computes, so no argument of a test call stands next to it.
//! It needs one replaced line in the whole file, inside a plain function that
//! the test file imports, an exact matcher with a literal expected side, and
//! test files that leave the built-ins the reading used alone.

use super::unseen_change::{
    CONTENT_MATCHERS, analyzed_source, owner_versions, source_only_reads_global,
};
use super::*;
use crate::analysis::language::typescript::version_run::{
    Observed, ObservingFile, OwnerVersions, Pin, PinnedFile, Witness, change_is_witnessed,
    runs_as_read,
};

/// The sentence for a change that a related assertion tells apart. The changed
/// line comes with its number, its text and its old text.
pub(super) fn ts_computed_value_witness(
    (line, line_text, old_line_text): (usize, &str, Option<&str>),
    math_patched_elsewhere: bool,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    sources: Option<&std::collections::HashMap<PathBuf, String>>,
) -> Option<String> {
    let root = workspace_root?;
    // A method runs on an object the test makes from its class.
    let class = owner
        .class_name
        .as_deref()
        .filter(|_| owner.owner_kind == OwnerKind::Method);
    if class.is_none()
        && !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
    {
        return None;
    }
    let mut files: Vec<PinnedFile> = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        let is_the_owners = match class {
            // What the runner loads first can put another method on the class.
            Some(class) => {
                candidate.relation.uses_oracle()
                    && imports_only_from_the_owner(test, class, owner, alias_map, workspace_root)
                    && sources.is_some_and(|sources| runs_as_read(root, &test.file, sources))
            }
            None => calls_the_owner_itself(candidate, owner, alias_map, workspace_root),
        };
        if !is_the_owners {
            continue;
        }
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
                    receivers: unshadowed_owner_namespace_receivers(
                        test,
                        owner,
                        alias_map,
                        workspace_root,
                    ),
                    defaults: default_import_locals(test, owner, alias_map, workspace_root, true)
                        .into_iter()
                        .map(String::from)
                        .collect(),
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
    let versions = OwnerVersions {
        name: class.unwrap_or(&owner.name).to_string(),
        ..owner_versions(line, line_text, old_line_text?, owner, root)?
    };
    let Witness {
        path,
        line: asserted,
        results,
        globals,
    } = change_is_witnessed(versions, files)?;
    if globals.iter().any(|global| {
        (math_patched_elsewhere && *global == "Math")
            || sources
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
        "The exact assertion at {}:{asserted} tells the two versions of `{}` apart{results}.",
        normalized_path(&path),
        owner.name
    ))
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
            settles: false,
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
        settles: assertion.settles_subject,
        line: assertion.line,
    })
}
