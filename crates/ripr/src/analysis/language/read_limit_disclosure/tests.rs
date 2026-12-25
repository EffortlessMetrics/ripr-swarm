#![cfg(not(ripr_lib_test_skip = "analysis::language::read_limit_disclosure"))]
use super::*;

const RECOVERY: &str = "Raise RIPR_TEST_MAX_FILE_READ_BYTES and/or RIPR_TEST_MAX_WORKSPACE_READ_BYTES, then re-run the analysis.";

fn refusal(name: &str) -> (String, String) {
    (name.to_string(), format!("file_read_capped: {name}"))
}

fn read_limit_entries(limitations: &[AnalysisLimitation]) -> Vec<&AnalysisLimitation> {
    limitations
        .iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("file_read_capped"))
        })
        .collect()
}

#[test]
fn under_cap_lists_every_refusal_sorted_without_summary() -> Result<(), String> {
    // Input in walk (unsorted) order: the disclosure must come out in a
    // stable sorted order either way.
    let limitations = bounded_read_limit_limitations(
        "testlang",
        vec![
            refusal("src/zeta.ts"),
            refusal("src/alpha.ts"),
            refusal("src/mid.ts"),
        ],
        &[],
        RECOVERY,
    )?;
    assert_eq!(limitations.len(), 3, "no summary entry under the cap");
    assert_eq!(
        limitations
            .iter()
            .map(|limitation| limitation.path.as_deref())
            .collect::<Vec<_>>(),
        vec![
            Some("src/alpha.ts"),
            Some("src/mid.ts"),
            Some("src/zeta.ts")
        ],
        "sample must be sorted by path",
    );
    assert!(
        limitations
            .iter()
            .all(|limitation| limitation.affected_items == Some(1)),
        "per-file entries count one refused file each",
    );
    assert!(
        limitations.iter().all(|limitation| {
            matches!(
                limitation.recovery.kind,
                AnalysisRecoveryKind::IncreaseConfiguredLimit
            )
        }),
        "recovery must name the configured limit knob",
    );
    Ok(())
}

#[test]
fn over_cap_bounds_entries_and_preserves_the_refused_total() -> Result<(), String> {
    let total = MAX_READ_LIMIT_SAMPLE_PATHS + 7;
    let refusals = (0..total)
        .map(|index| refusal(&format!("pkg/{index:04}.py")))
        .rev()
        .collect::<Vec<_>>();
    let limitations = bounded_read_limit_limitations("testlang", refusals, &[], RECOVERY)?;
    assert_eq!(
        limitations.len(),
        MAX_READ_LIMIT_SAMPLE_PATHS + 1,
        "bounded sample plus exactly one summary entry"
    );
    let summary = limitations
        .last()
        .ok_or_else(|| "summary entry must exist when the sample overflows".to_string())?;
    let detail = summary
        .bounded_detail
        .as_deref()
        .ok_or_else(|| "summary must carry a detail".to_string())?;
    assert!(
        detail.starts_with("testlang_read_limit_sampled:"),
        "summary must carry the machine-readable prefix, got {detail:?}"
    );
    assert_eq!(
        summary.affected_items,
        Some(total as u64),
        "summary must carry the true refused count"
    );
    assert!(
        detail.contains(&total.to_string()),
        "summary detail must disclose the true refused count: {detail}"
    );
    assert!(
        detail.contains(&format!("{}", total - MAX_READ_LIMIT_SAMPLE_PATHS)),
        "summary detail must disclose the folded remainder: {detail}"
    );
    assert!(
        detail.contains("not materialized in output"),
        "summary must state why the full list is absent: {detail}"
    );
    assert!(
        summary.path.is_none(),
        "the folded summary names no single path, got {:?}",
        summary.path
    );
    assert_eq!(
        read_limit_entries(&limitations).len(),
        MAX_READ_LIMIT_SAMPLE_PATHS,
        "only the sample keeps per-file entries"
    );
    assert_eq!(
        limitations[..MAX_READ_LIMIT_SAMPLE_PATHS]
            .iter()
            .map(|limitation| limitation.path.clone())
            .collect::<Vec<_>>(),
        (0..MAX_READ_LIMIT_SAMPLE_PATHS)
            .map(|index| Some(format!("pkg/{index:04}.py")))
            .collect::<Vec<_>>(),
        "sample must be the sorted prefix of the refusal set"
    );
    Ok(())
}

#[test]
fn sample_is_byte_stable_regardless_of_input_order() -> Result<(), String> {
    let forward = (0..MAX_READ_LIMIT_SAMPLE_PATHS + 3)
        .map(|index| refusal(&format!("f{index}.ts")))
        .collect::<Vec<_>>();
    let reversed = forward.iter().rev().cloned().collect::<Vec<_>>();
    let first = bounded_read_limit_limitations("testlang", forward, &[], RECOVERY)?;
    let second = bounded_read_limit_limitations("testlang", reversed, &[], RECOVERY)?;
    assert_eq!(
        first, second,
        "same workspace must emit identical disclosure"
    );
    Ok(())
}

#[test]
fn empty_refusal_list_discloses_nothing() -> Result<(), String> {
    let limitations = bounded_read_limit_limitations("testlang", Vec::new(), &[], RECOVERY)?;
    assert!(limitations.is_empty());
    Ok(())
}

#[test]
fn a_refused_changed_file_is_named_before_any_other() -> Result<(), String> {
    let refusals = (0..MAX_READ_LIMIT_SAMPLE_PATHS + 3)
        .map(|index| refusal(&format!("a/{index}.ts")))
        .chain([refusal("z/changed.ts")])
        .collect::<Vec<_>>();
    let changed = ["z/changed.ts".to_string()];
    let limitations =
        bounded_read_limit_limitations("testlang", refusals.clone(), &changed, RECOVERY)?;
    let first = limitations.first().ok_or("no limitation")?;
    assert_eq!(first.path.as_deref(), Some("z/changed.ts"));
    let says_unchecked = |limitation: &AnalysisLimitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("changes were not checked"))
    };
    assert!(says_unchecked(first), "{first:?}");
    assert_eq!(
        limitations.iter().filter(|l| says_unchecked(l)).count(),
        1,
        "an unchanged file says nothing about changes"
    );

    // More changed files than the sample holds: the summary counts them.
    let all_changed: Vec<String> = refusals.iter().map(|(path, _)| path.clone()).collect();
    let limitations = bounded_read_limit_limitations("testlang", refusals, &all_changed, RECOVERY)?;
    let summary = limitations
        .last()
        .and_then(|limitation| limitation.bounded_detail.as_deref())
        .ok_or("no summary")?;
    assert!(
        summary.contains(&format!(
            "{} of the refused files are changed in this diff",
            MAX_READ_LIMIT_SAMPLE_PATHS + 4
        )),
        "{summary}"
    );
    Ok(())
}
