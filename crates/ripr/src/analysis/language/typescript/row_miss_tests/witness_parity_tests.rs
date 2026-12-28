//! #6408. Freeze adapter observations separately from the shared projection.
//! These fixtures run through the same producer for two distinct languages.

use super::*;
use crate::analysis::witness::project_split_boundary;

const AT_EXACT: &str =
    "test('at boundary exact', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n";

#[test]
fn split_predicate_rows_survive_source_and_projection_reordering() -> Result<(), String> {
    check_orders(&[&[BELOW_EXACT, AT_WEAK], &[AT_WEAK, BELOW_EXACT]])
}

/// Changing >= to > returns 100 instead of 90 at the boundary. Both are
/// truthy and the result at 50 stays 50. Only the exact check at 100 notices.
#[test]
fn only_the_exact_boundary_row_witnesses_the_change() -> Result<(), String> {
    check_orders(&[
        &[BELOW_EXACT, AT_WEAK, AT_EXACT],
        &[BELOW_EXACT, AT_EXACT, AT_WEAK],
        &[AT_WEAK, BELOW_EXACT, AT_EXACT],
        &[AT_WEAK, AT_EXACT, BELOW_EXACT],
        &[AT_EXACT, BELOW_EXACT, AT_WEAK],
        &[AT_EXACT, AT_WEAK, BELOW_EXACT],
    ])
}

fn check_orders(orders: &[&[&str]]) -> Result<(), String> {
    let root = ts_unique_tempdir("split-predicate")?;
    let result = orders.iter().try_for_each(|order| {
        let source = format!("{IMPORT}{}", order.concat());
        let expect_witness = order.contains(&AT_EXACT);
        let ts = check_case(
            &root,
            "ts",
            DomainLanguageId::TypeScript,
            OWNER_SOURCE,
            &source,
            expect_witness,
        )?;
        let js = check_case(
            &root,
            "js",
            DomainLanguageId::JavaScript,
            &OWNER_SOURCE.replace(": number", ""),
            &source,
            expect_witness,
        )?;
        assert_ne!(ts, js);
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn check_case(
    base: &Path,
    ext: &str,
    language: DomainLanguageId,
    owner_source: &str,
    source: &str,
    expect_witness: bool,
) -> Result<String, String> {
    let root = base.join(ext);
    let owner_path = format!("src/pricing.{ext}");
    let test_path = format!("tests/pricing.test.{ext}");
    let file = Path::new(&owner_path);
    for (path, text) in [(&owner_path, owner_source), (&test_path, source)] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("fixture parent")?)
            .map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let Change { line, text } = PREDICATE_CHANGE;
    assert_eq!(owner_source.lines().nth(line - 1), Some(text));
    let owners = extract_owners(file, owner_source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "applyDiscount")
        .ok_or("missing owner")?;
    let tests = extract_tests(Path::new(&test_path), source);
    let index = ReExportIndex::empty();
    let candidates = related_test_candidates(
        owner,
        &tests,
        Some(&root),
        &index,
        None,
        &RelationIndex::empty(),
    );
    let shape = classify_probe_shape_detail(text);
    let boundary = ts_predicate_boundary(&shape, text);
    let fact =
        ts_boundary_fact_for_change(&shape, line, text, owner, Some(&root)).ok_or("no boundary")?;
    assert_eq!(
        fact.evidence_line(),
        "typescript_boundary_input: parameter=total;index=0;operand=100;value=100"
    );
    let context = TsBoundaryRowContext {
        boundary: &boundary,
        boundary_fact: Some(&fact),
        line_text: text,
        source_line: text,
        owner,
        sibling_tests: &tests,
        alias_map: None,
        workspace_root: Some(&root),
        pin_facts: None,
        equality_negation: false,
        reexport_index: Some(&index),
        witness_literals: None,
        operator_differs: None,
        only_new_returns: None,
        returns_expected: None,
        strictness: None,
        changed_line: owner.start_line + 1,
    };
    let mut activations = Vec::new();
    let mut assessments = Vec::new();
    for candidate in &candidates {
        let activation = ts_predicate_boundary_row_activation(&context, candidate);
        activations.push(activation);
        let assessment = match activation {
            TypeScriptPredicateActivation::ReachedWithoutDiscriminator => {
                "reached_without_discriminator"
            }
            TypeScriptPredicateActivation::MissedBoundary => "missed_boundary",
            TypeScriptPredicateActivation::Witnessed => "witnessed",
            other => return Err(format!("unexpected activation {other:?}")),
        };
        assessments.push((candidate.test.name.as_str(), assessment));
    }
    let witnessed = ts_predicate_boundary_witnessed_by_rows(&boundary, &activations);
    assert_eq!(witnessed, expect_witness);
    let rows = related_tests_for_candidates(&candidates, Some(&shape.family));
    assert_eq!(output_language_for(file), language);
    let digest = project_split_boundary(
        output_language_for(file),
        &owner.name,
        &[
            &owner_path,
            owner_source,
            &test_path,
            source,
            &line.to_string(),
            text,
        ],
        fact.evidence_line(),
        &rows,
        &assessments,
        witnessed,
    )?;

    // Freeze the observed decision. It never supplies the producer rows above.
    let finding = classify_change(file, line, text, &owners, &tests, Some(&root), &index, None)
        .ok_or("missing finding")?;
    assert_eq!(finding.language, Some(language));
    if expect_witness {
        // An exposed finding clears every public miss. The projection above
        // must still distinguish the two exact assertions by their inputs.
        assert_eq!(finding.class, ExposureClass::Exposed);
        assert_eq!(finding.related_tests.len(), 3);
        for name in ["below", "at boundary weak", "at boundary exact"] {
            assert_eq!(miss_of(&finding, name)?, None);
        }
        return Ok(digest);
    }
    weakly(&finding);
    assert_eq!(finding.related_tests.len(), 2);
    assert_eq!(
        miss_of(&finding, "below")?,
        Some(RelatedTestMiss::MissingInput)
    );
    assert_eq!(
        miss_of(&finding, "at boundary weak")?,
        Some(RelatedTestMiss::WeakAssertion)
    );
    Ok(digest)
}
