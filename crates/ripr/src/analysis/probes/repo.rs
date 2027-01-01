use super::super::rust_index::{
    FunctionSummary, RustIndex, error_path_twins, find_file_facts, find_owner_function,
};
use super::SeededProbe;
use super::expectations::{expected_sinks, required_oracles};
use super::family::family_for_probe_shape;
use super::ids::repo_probe_id;
use crate::analysis::diagnostic_origin::ParserByteSpan;
use crate::domain::{DeltaKind, Probe, ProbeFamily, SourceLocation};
use std::collections::HashMap;
use std::path::Path;

#[cfg(test)]
pub fn probes_for_repo_file(root: &Path, path: &Path, index: &RustIndex) -> Vec<Probe> {
    probes_for_repo_file_seeded(root, path, index)
        .into_iter()
        .map(|seeded| seeded.probe)
        .collect()
}

pub(crate) fn probes_for_repo_file_seeded(
    root: &Path,
    path: &Path,
    index: &RustIndex,
) -> Vec<SeededProbe> {
    let mut probes = Vec::new();
    let Some(facts) = index.files().get(path) else {
        return probes;
    };

    // #6914: one error behavior, one repo probe.
    let twins = error_path_twins(&facts.probe_shapes, &facts.source);
    for (shape, twin) in facts.probe_shapes.iter().zip(twins) {
        if twin {
            continue;
        }
        let family = family_for_probe_shape(shape.kind);

        // #3284: harness-role functions never enter the production
        // subject inventory. A cfg(test)-module helper inside a
        // production file still contributes probe shapes to the file
        // facts; an owner carrying an unambiguous test/evidence role is
        // skipped, mirroring the diff path and the seam inventory.
        // #9119: a production fn sharing a physical line with a #[test]
        // fn stays production-eligible (fail closed), matching
        // `changed_line_is_test_evidence` in probes/diff.rs.
        let owner_function = find_owner_function(index, path, shape.start_line());
        if owner_function.is_some_and(|function| {
            repo_owner_is_unambiguous_test_evidence(index, path, shape.start_line(), function)
        }) {
            continue;
        }
        // Include facts keep their fragment path for source locations, while
        // `facts::resolve_repository_local_includes` rebases the symbol
        // identity to the parent compilation unit. Normalize that identity
        // here so repo probes remain stable across host path separators.
        let owner = owner_function.map(|function| {
            let mut owner = function.id.clone();
            owner.0 = owner.0.replace('\\', "/");
            owner
        });
        // Ordinal 1 here; post-hoc dedup below handles collisions.
        let id = repo_probe_id(path, &family, owner.as_ref(), &shape.text, 1);

        let expected_sinks = expected_sinks(&shape.text, &family);
        let required_oracles = required_oracles(&shape.text, &family);

        let probe = Probe {
            before_condition: None,
            id,
            location: SourceLocation::new(root.join(path), shape.start_line(), 1),
            owner,
            family,
            delta: DeltaKind::Unknown,
            before: None,
            after: Some(shape.text.to_string()),
            expression: shape.text.to_string(),
            expected_sinks,
            required_oracles,
        };
        let parser_span = (shape.start_line == shape.end_line)
            .then(|| ParserByteSpan::same_line(&shape.text, shape.start_byte()))
            .flatten();
        probes.push(SeededProbe::maybe_with_span(probe, parser_span));
    }

    // RIPR-SPEC-0369 (#12006): a `verus! { .. }` token tree is Verus syntax,
    // which the syntax index does not parse, so the loop above seeds nothing
    // inside it. Without one probe per region a repository run over a
    // Verus-only file would report nothing, and silence reads as "nothing to
    // see". The region is a file-level fact, so it is seeded here, outside the
    // per-shape loop, as a `static_unknown` probe the Rust adapter names with
    // the same limitation the diff path uses. It credits no test.
    for (ordinal, region) in super::macro_definition::verus_regions(&facts.source)
        .into_iter()
        .enumerate()
    {
        let expression = format!(
            "verus! {{ .. }} (lines {}-{})",
            region.start_line, region.end_line
        );
        let id = repo_probe_id(
            path,
            &ProbeFamily::StaticUnknown,
            None,
            &expression,
            u32::try_from(ordinal + 1).unwrap_or(u32::MAX),
        );
        probes.push(SeededProbe::from_probe(Probe {
            before_condition: None,
            id,
            location: SourceLocation::new(root.join(path), region.start_line, 1),
            owner: None,
            family: ProbeFamily::StaticUnknown,
            delta: DeltaKind::Unknown,
            before: None,
            after: Some(expression.clone()),
            expression,
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        }));
    }

    // Post-hoc collision de-dup: if two probes got the same id, append .2, .3, …
    // to the 2nd+ occurrences.
    let mut seen: HashMap<String, u32> = HashMap::new();
    for seeded in probes.iter_mut() {
        let count = seen.entry(seeded.probe.id.0.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            seeded.probe.id.0 = format!("{}.{}", seeded.probe.id.0, count);
        }
    }

    probes
}

/// Whether a repo-mode probe whose `find_owner_function` owner carries an
/// evidence role should still be skipped.
///
/// Ownership is line-granular: a production fn and a `#[test]` fn opening
/// on one physical line both own it, and the later-listed one wins
/// `find_owner_function`. Without columns the line cannot be attributed
/// to the test, so it stays production-eligible (fail closed) rather than
/// silently dropping the production candidate. Only the shared boundary
/// line is ambiguous; later lines inside the nested evidence fn's body
/// are unambiguously test evidence (#9076 / #9119).
///
/// Copied from `changed_line_is_test_evidence` in `probes/diff.rs` and
/// extended here for a production fn that *ends* on the line where a
/// test starts (different start lines). The helper lives in this file so
/// the busy diff-mode lane is untouched.
fn repo_owner_is_unambiguous_test_evidence(
    index: &RustIndex,
    path: &Path,
    line: usize,
    function: &FunctionSummary,
) -> bool {
    if !function.source_role.is_evidence_role() {
        return false;
    }
    let shares_line_with_production = line == function.start_line
        && find_file_facts(index, path).is_some_and(|facts| {
            facts.functions.iter().any(|other| {
                !other.source_role.is_evidence_role()
                    && other.start_line <= line
                    && line <= other.end_line
                    && (other.start_line == function.start_line || other.end_line == line)
            })
        });
    !shares_line_with_production
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cfg_test_leak_tests;

#[cfg(test)]
mod verus_region_tests;
