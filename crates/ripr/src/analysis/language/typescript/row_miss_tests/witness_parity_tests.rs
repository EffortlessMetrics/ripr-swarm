//! #6408. Freeze adapter observations separately from the shared projection.
//! These fixtures run through the same producer for two distinct languages.

use super::*;
use crate::analysis::witness::project_split_boundary;

#[test]
fn split_predicate_rows_survive_source_and_projection_reordering() -> Result<(), String> {
    let root = ts_unique_tempdir("split-predicate")?;
    let result = check_cases(&root);
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn check_cases(root: &Path) -> Result<(), String> {
    for [first, second] in [[BELOW_EXACT, AT_WEAK], [AT_WEAK, BELOW_EXACT]] {
        let source = format!("{IMPORT}{first}{second}");
        let ts = check_case(
            root,
            "ts",
            DomainLanguageId::TypeScript,
            OWNER_SOURCE,
            &source,
        )?;
        let js = check_case(
            root,
            "js",
            DomainLanguageId::JavaScript,
            &OWNER_SOURCE.replace(": number", ""),
            &source,
        )?;
        assert_ne!(ts, js);
    }
    Ok(())
}

fn check_case(
    base: &Path,
    ext: &str,
    language: DomainLanguageId,
    owner_source: &str,
    source: &str,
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
            other => return Err(format!("unexpected activation {other:?}")),
        };
        assessments.push((candidate.test.name.as_str(), assessment));
    }
    assert!(!ts_predicate_boundary_witnessed_by_rows(
        &boundary,
        &activations
    ));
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
    )?;

    // Freeze the observed decision. It never supplies the producer rows above.
    let finding = classify_change(file, line, text, &owners, &tests, Some(&root), &index, None)
        .ok_or("missing finding")?;
    weakly(&finding);
    assert_eq!(finding.language, Some(language));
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
