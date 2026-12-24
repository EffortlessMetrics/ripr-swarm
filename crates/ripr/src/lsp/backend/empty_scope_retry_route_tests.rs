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
            || !message.contains("run ripr.refresh")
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
