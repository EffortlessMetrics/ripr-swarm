use super::*;

/// #4692: compare the actual guidance selection and both renderers without
/// tracing or a preparation probe. An edit after preparation must be refused
/// before the borrowed index can supply the old guidance.
#[test]
fn prepared_guidance_matches_recompute_and_rejects_source_drift() -> Result<(), String> {
    use crate::app::agent_brief::{
        AgentBriefLine, AgentBriefPolicy, AgentBriefResolvedWorkingSet, BoundedAgentBrief,
    };
    use crate::output::review_comments::{
        DEFAULT_REVIEW_MAX_SUMMARY_ITEMS, ReviewCommentsAnalysisScope, ReviewCommentsRenderContext,
        render_review_comments_json_with_scope, render_review_comments_markdown_with_scope,
    };

    let fixture = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = fixture.path();
    write_file(
        &root.join("Cargo.toml"),
        "[package]\nname = \"price\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    let source = "pub fn price(n: i32) -> i32 {\n    if n >= 10 { n - 2 } else { n }\n}\n";
    write_file(&root.join("src/lib.rs"), source)?;
    let test = "#[test]\nfn price_is_positive() { assert!(price::price(12) > 0); }\n";
    write_file(&root.join("tests/price.rs"), test)?;
    let config = RiprConfig::default();
    let prepared = prepare_diff_scoped_classified_workspace(root, &config, None)?;
    let scope =
        AgentBriefResolvedWorkingSet::base("base", vec![AgentBriefLine::new("src/lib.rs", 2)]);
    let context = ReviewCommentsRenderContext {
        root,
        base: "base",
        head: "head",
        config: &config,
        mode: &crate::app::CheckInput::default().mode,
        suppression: None,
    };
    let render = |workspace: Option<&PreparedDiffScopedClassifiedWorkspace>| -> Result<_, String> {
        let mut consumer = BoundedAgentBrief::new(
            &scope,
            DEFAULT_REVIEW_MAX_SUMMARY_ITEMS,
            AgentBriefPolicy::from_config(&config),
        )?;
        let inventory = inventory_diff_scoped_streamed_seams_with_optional_prepared(
            root,
            &config,
            &scope.files,
            &[],
            &mut consumer,
            workspace,
        )?;
        inventory.require_complete_evidence("review-comments")?;
        let selection = consumer.selection()?;
        assert!(inventory.classified_seams_considered > 0);
        assert!(selection.returned > 0, "fixture must select guidance");
        let analysis_scope = ReviewCommentsAnalysisScope::limited_diff_scope(&scope, &inventory);
        Ok((
            render_review_comments_json_with_scope(
                &context,
                &scope,
                &selection,
                &analysis_scope,
                None,
            )?,
            render_review_comments_markdown_with_scope(
                &context,
                &scope,
                &selection,
                &analysis_scope,
                None,
            ),
        ))
    };
    assert_eq!(render(None)?, render(Some(&prepared))?);
    for (path, original) in [("src/lib.rs", source), ("tests/price.rs", test)] {
        // A same-length content change in either production or test evidence
        // leaves the set of paths and their sizes untouched.
        write_file(&root.join(path), &original.replace('1', "2"))?;
        let stale = render(Some(&prepared));
        assert!(
            matches!(stale, Err(ref error) if error.contains("prepared review guidance")),
            "prepared guidance accepted or misreported an edit to {path}",
        );
        write_file(&root.join(path), original)?;
    }
    Ok(())
}
