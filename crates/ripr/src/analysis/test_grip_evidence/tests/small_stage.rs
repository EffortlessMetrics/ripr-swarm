//! #8629: a small stage of one function shares its scans, and the files of the
//! related tests are read together. Both guards count work, not time.

use super::*;
use crate::analysis::syntax::nesting_parse_calls;

fn json(evidence: &[TestGripEvidence]) -> Result<String, String> {
    serde_json::to_string(evidence).map_err(|error| error.to_string())
}

#[test]
fn a_one_function_stage_starts_on_the_calling_thread() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let index = index_from_files(&[
        (
            path.clone(),
            "pub fn band(x: u32) -> u32 {\n    if x > 10 { return 1; }\n    if x > 5 { return 2; }\n    3\n}\n\n\
             pub fn flag(x: u32) -> bool { x > 7 }\n",
        ),
        (
            PathBuf::from("tests/band.rs"),
            "#[test]\nfn high() { assert_eq!(band(11), 1); }\n\n\
             #[test]\nfn set() { assert!(flag(8)); }\n",
        ),
    ])?;
    let all = inventory_seams_from_index(&[path], &index);
    let one_function: Vec<RepoSeam> = all
        .iter()
        .filter(|seam| seam.owner().ends_with("band"))
        .cloned()
        .collect();
    assert!(one_function.len() > 1, "premise: several seams, one owner");
    assert!(one_function.len() < all.len(), "premise: several owners");
    let run = |seams: &[RepoSeam]| {
        let before = SEAMS_EVALUATED_ON_THREAD.with(std::cell::Cell::get);
        let evidence = EvidencePass::new(&index).evidence_for(seams);
        let here = SEAMS_EVALUATED_ON_THREAD.with(std::cell::Cell::get) - before;
        (evidence, here)
    };
    let (evidence, here) = run(&one_function);
    // One worker has nothing to share out (the parse budget of
    // `cli_smoke::agent_loop_work_budget` runs that way).
    let expected = usize::from(rayon::current_num_threads() > 1);
    assert_eq!(
        here, expected,
        "the heaviest seam, where its scans may fan out"
    );
    let (_, here) = run(&all);
    assert_eq!(here, 0, "unrelated seams all go to the pool");

    // A caller on the pool may not fan out, so it queues every seam. The
    // evidence is the same either way.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .map_err(|error| error.to_string())?;
    let queued = pool.install(|| EvidencePass::new(&index).evidence_for(&one_function));
    assert_eq!(evidence.len(), one_function.len());
    assert_eq!(json(&evidence)?, json(&queued)?);
    Ok(())
}

#[test]
fn the_files_of_the_related_tests_are_read_on_the_pool() -> Result<(), String> {
    const FILES: usize = 6;
    let mut files = vec![(
        PathBuf::from("src/lib.rs"),
        "pub fn gate(x: u32) -> bool { x > 10 }\n".to_string(),
    )];
    files.extend((0..FILES).map(|at| {
        (
            PathBuf::from(format!("tests/gate_{at}.rs")),
            format!("#[test]\nfn passes_{at}() {{ assert_eq!(gate(11), true); }}\n"),
        )
    }));
    let files: Vec<(PathBuf, &str)> = files
        .iter()
        .map(|(path, source)| (path.clone(), source.as_str()))
        .collect();
    let index = index_from_files(&files)?;
    let context = CompactGripContext::new(&index);
    let related: Vec<(&TestSummary, RelationReason)> = index
        .tests()
        .iter()
        .map(|test| (test, RelationReason::DirectOwnerCall))
        .collect();
    assert_eq!(related.len(), FILES);
    assert!(rayon::current_thread_index().is_none(), "premise");

    let before = nesting_parse_calls();
    let views = credited_related_tests(
        &context,
        None,
        &related,
        false,
        SeamKind::PredicateBoundary,
        "x > 10",
        None,
    );
    let here = nesting_parse_calls() - before;
    assert_eq!(views.views.len(), related.len());
    let expected = if rayon::current_num_threads() > 1 {
        0
    } else {
        FILES
    };
    assert_eq!(here, expected, "test files the calling thread read itself");
    assert!(views.views.iter().all(|view| view.assertions.len() == 1));
    Ok(())
}
