#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;

/// The route must name only base settings the server accepts: the
/// `baseRef` session option (VS Code `ripr.baseRef`). Following a route
/// to a `ripr.toml` key the config owner rejects would pause analysis.
#[test]
fn empty_scope_retry_route_names_only_accepted_base_settings() -> Result<(), String> {
    let rejected = crate::config::parse_config_diagnostic("[lsp]\nbase_ref = \"main\"\n");
    if rejected.is_ok() {
        return Err("ripr.toml now accepts [lsp] base_ref; revisit the route".to_string());
    }
    let route = EMPTY_SCOPE_LSP_RETRY_ROUTE;
    if route.contains("base_ref") || route.contains("ripr.toml") {
        return Err(format!("route names a rejected ripr.toml key: {route}"));
    }
    if !route.contains("`baseRef`") || !route.contains("`ripr.baseRef`") {
        return Err(format!(
            "route must name the accepted base settings: {route}"
        ));
    }
    let mut options = serde_json::Map::new();
    options.insert("baseRef".to_string(), serde_json::json!("origin/release"));
    let mut config = LspAnalysisConfig::default();
    super::super::config::apply_session_options(&mut config, &options)?;
    if config.base_ref.as_deref() != Some("origin/release") {
        return Err(format!("baseRef must set the base: {:?}", config.base_ref));
    }
    Ok(())
}

/// #20388: when untracked files ripr reads exist, an empty scope names them
/// and the staging remedy instead of base advice, and a scope that has
/// findings or no untracked file keeps its own sentence.
#[test]
fn empty_scope_disclosure_names_untracked_files_instead_of_base_advice() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind;
    use crate::analysis_outcome::{AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts};
    let untracked = vec!["src/fresh.rs".to_string(), "src/line\nbreak.rs".to_string()];
    for kind in [
        AnalysisOutcomeKind::NoScope,
        AnalysisOutcomeKind::NoChangedLines,
        AnalysisOutcomeKind::NoBehavioralCandidates,
    ] {
        // A comment-only edit: changed lines, no behavioral candidate.
        let counts = if kind == AnalysisOutcomeKind::NoBehavioralCandidates {
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 1,
                ..AnalysisOutcomeCounts::default()
            }
        } else {
            AnalysisOutcomeCounts::default()
        };
        let outcome = AnalysisOutcome::new(
            kind,
            AnalysisIdentity {
                base_revision: Some("origin/main".to_string()),
                ..AnalysisIdentity::default()
            },
            counts,
            Vec::new(),
        )?;
        let message = empty_scope_disclosure(Some(&outcome), None, false, &untracked)
            .ok_or_else(|| format!("disclosure expected for {kind:?}"))?;
        if !message.contains("src/fresh.rs")
            || !message.contains("src/linebreak.rs")
            || message.contains('\n')
            || !message.contains("`git add -N <path>`")
            || !message.contains("run `ripr: Refresh Full Analysis` (`ripr.refresh`)")
            || !message.ends_with("This is not an all-clear.")
            || message.contains("baseRef")
            || message.contains("ripr check")
        {
            return Err(format!(
                "{kind:?}: untracked files must be named: {message}"
            ));
        }
        // Control: no untracked file keeps the base route.
        let message = empty_scope_disclosure(Some(&outcome), None, false, &[])
            .ok_or_else(|| format!("disclosure expected for {kind:?}"))?;
        if message.contains("Untracked") || !message.contains("baseRef") {
            return Err(format!("{kind:?}: base route expected: {message}"));
        }
        // Control: a projection that has items stays silent.
        if empty_scope_disclosure(Some(&outcome), None, true, &untracked).is_some() {
            return Err(format!("{kind:?}: a scope with items must stay silent"));
        }
    }
    let complete = AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteNoFindings,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 1,
            finding_count: 0,
        },
        Vec::new(),
    )?;
    if empty_scope_disclosure(Some(&complete), None, false, &untracked).is_some() {
        return Err("a complete analysis must stay silent".to_string());
    }
    Ok(())
}

/// #17514/#20388: an untracked file's name is repository text. In the
/// Markdown hover it must not render as a link or image, while the sentence's
/// own `git add -N` code span stays a code span.
#[test]
fn untracked_file_name_with_link_syntax_renders_no_live_link_in_the_hover() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind;
    use pulldown_cmark::{Event, Parser, Tag};

    let untracked = vec![
        "[docs](https:evil.example).rs".to_string(),
        "![i](https:evil.example).rs".to_string(),
        "<https:evil.example>.rs".to_string(),
    ];
    let state = untracked_no_evidence_state(AnalysisOutcomeKind::NoScope, &untracked)
        .ok_or("an empty scope with untracked files must have a hover state")?;
    let hover = crate::lsp::hover::hover_response_without_evidence(state, &["Rust".to_string()]);
    let md = match &hover.contents {
        tower_lsp_server::ls_types::HoverContents::Markup(content) => content.value.clone(),
        other => return Err(format!("expected MarkupContent, got {other:?}")),
    };
    if !md.contains("evil.example") || !md.contains("docs") {
        return Err(format!("the file names must stay readable: {md}"));
    }
    let mut remedy_is_code = false;
    for event in Parser::new(&md) {
        match event {
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                return Err(format!("hover renders a live link to {dest_url}:\n{md}"));
            }
            Event::Code(code) if code.as_ref() == "git add -N <path>" => remedy_is_code = true,
            _ => {}
        }
    }
    if !remedy_is_code {
        return Err(format!("the remedy must stay a code span:\n{md}"));
    }
    // The diagnostic message is plain text and keeps the name as written.
    let plain = untracked_scope_disclosure(&untracked)
        .ok_or("untracked files must have a diagnostic sentence")?;
    if !plain.contains("[docs](https:evil.example).rs") {
        return Err(format!("the diagnostic sentence must stay plain: {plain}"));
    }
    // Controls: no hover state without an untracked file or an empty scope.
    if untracked_no_evidence_state(AnalysisOutcomeKind::NoScope, &[]).is_some()
        || untracked_no_evidence_state(AnalysisOutcomeKind::CompleteNoFindings, &untracked)
            .is_some()
    {
        return Err("only an empty scope with untracked files has this state".to_string());
    }
    Ok(())
}
