fn projected(text: &str, roots: &[&str]) -> String {
    let spellings = root_spellings(&roots.iter().map(|r| r.to_string()).collect::<Vec<_>>());
    let mut value = Value::String(text.to_string());
    project_root_relative_with(&mut value, &spellings);
    value.as_str().unwrap_or_default().to_string()
}

#[test]
fn root_projection_matches_given_and_canonical_spellings() {
    let roots = ["/var/w/repo-link", "/private/var/w/repo"];
    assert_eq!(projected("/var/w/repo-link/a/b.json", &roots), "a/b.json");
    assert_eq!(
        projected("/private/var/w/repo/a/b.json", &roots),
        "a/b.json"
    );
    assert_eq!(projected("/private/var/w/repo", &roots), ".");
}

#[test]
fn root_projection_never_rewrites_a_filesystem_root() {
    assert_eq!(projected("/usr/lib/x", &["/"]), "/usr/lib/x");
    assert!(root_spellings(&["/".to_string(), "".to_string()]).is_empty());
    // A relative root such as `.` must never rewrite every dot.
    assert!(root_spellings(&[".".to_string(), "repo".to_string()]).is_empty());
    assert_eq!(projected("a.b/c.d", &["."]), "a.b/c.d");
}

#[test]
fn root_projection_trims_trailing_separators() {
    assert_eq!(projected("/w/repo/a/b", &["/w/repo/"]), "a/b");
    assert_eq!(projected("/w/repo", &["/w/repo/"]), ".");
}

#[test]
fn root_projection_leaves_sibling_prefixes_alone() {
    assert_eq!(projected("/w/repo2/x", &["/w/repo"]), "/w/repo2/x");
    assert_eq!(projected("/q/w/repo/x", &["/w/repo"]), "/q/w/repo/x");
}

#[test]
fn root_projection_keeps_bare_root_arguments_runnable() {
    assert_eq!(
        projected("ripr check --root /w/repo check", &["/w/repo"]),
        "ripr check --root . check"
    );
    assert_eq!(projected("see /w/repo...", &["/w/repo"]), "see ....");
    assert_eq!(projected("see /w/repo… ", &["/w/repo"]), "see .… ");
    assert_eq!(projected("https:///w/repo/x", &["/w/repo"]), "https:///x");
}

#[test]
fn root_projection_keeps_unix_backslashes_literal() {
    // On Unix a backslash is a legal name character, so a root ending in
    // one keeps it, and a backslash after a Unix root is not a separator.
    let unix_root = "/w/repo\\";
    assert_eq!(
        root_spellings(&[unix_root.to_string()]),
        vec![RootSpelling {
            text: unix_root.to_string(),
            windows: false,
        }]
    );
    assert_eq!(
        projected("/w/repo\\/target/result.json", &[unix_root]),
        "target/result.json"
    );
    assert_eq!(projected("/w/repo\\", &[unix_root]), ".");
    // A Windows-form root still trims and normalizes its backslashes.
    let up = 'C';
    assert_eq!(
        projected(
            &format!("{up}:/w/repo/a.json"),
            &[format!("{up}:\\w\\repo\\").as_str()]
        ),
        "a.json"
    );
    // The `/w/repo` sibling with a literal backslash name is untouched.
    assert_eq!(
        projected("/w/repo\\x/a.json", &["/w/repo"]),
        "/w/repo\\x/a.json"
    );
    assert_eq!(projected("/w/repo/a\\b.json", &["/w/repo"]), "a\\b.json");
}

#[test]
fn root_projection_never_inserts_a_dot_before_a_child_name() {
    // Once a separator follows the root, the rest is a relative path,
    // even when its first name begins with whitespace or punctuation.
    assert_eq!(
        projected("/w/repo/ artifacts/after.json", &["/w/repo"]),
        " artifacts/after.json"
    );
    assert_eq!(
        projected("/w/repo/;x/after.json", &["/w/repo"]),
        ";x/after.json"
    );
    assert_eq!(projected("/w/repo/,x.json", &["/w/repo"]), ",x.json");
}

#[test]
fn root_projection_skips_every_consecutive_separator() {
    // `<root>//x` names `x`, never the absolute `/x` or `\\x`.
    assert_eq!(projected("/w/repo//x", &["/w/repo"]), "x");
    assert_eq!(
        projected("see /w/repo///x/y.rs", &["/w/repo"]),
        "see x/y.rs"
    );
    assert_eq!(projected("/w/repo//", &["/w/repo"]), ".");
    let up = 'C';
    let root = format!("{up}:\\w\\repo");
    assert_eq!(projected(&format!("{root}\\\\x"), &[root.as_str()]), "x");
    assert_eq!(projected(&format!("{root}\\/x"), &[root.as_str()]), "x");
    // A Unix root skips only `/`; a following backslash is a literal name.
    assert_eq!(projected("/w/repo/\\x", &["/w/repo"]), "\\x");
}

#[test]
fn root_projection_matches_unc_and_verbatim_unc_roots() {
    let unc = "\\\\server\\share";
    let forward = "//server/share";
    for text in [
        format!("{unc}\\a.json"),
        format!("{forward}\\a.json"),
        format!("{forward}/a.json"),
        format!("{unc}/a.json"),
    ] {
        assert_eq!(projected(&text, &[unc]), "a.json", "{text}");
    }
    let spellings = root_spellings(&[unc.to_string()]);
    assert!(
        spellings.iter().all(|spelling| spelling.windows),
        "{spellings:?}"
    );
    assert!(
        spellings.iter().any(|spelling| spelling.text == unc),
        "{spellings:?}"
    );

    let verbatim = "\\\\?\\UNC\\server\\share";
    for text in [
        format!("{verbatim}\\a.json"),
        format!("{unc}\\a.json"),
        format!("{forward}\\a.json"),
        format!("{forward}/a.json"),
    ] {
        assert_eq!(projected(&text, &[verbatim]), "a.json", "{text}");
    }
}

#[test]
fn root_projection_keeps_backslashes_literal_on_a_double_slash_unix_root() {
    let root = "//x/y";
    assert_eq!(
        root_spellings(&[root.to_string()]),
        vec![RootSpelling {
            text: root.to_string(),
            windows: false,
        }]
    );
    assert_eq!(projected("//x/y/a.json", &[root]), "a.json");
    assert_eq!(projected("//x/y\\a.json", &[root]), "//x/y\\a.json");
}

#[test]
fn root_projection_keeps_bare_root_prose_punctuation() {
    assert_eq!(projected("/w/repo/", &["/w/repo"]), ".");
    assert_eq!(projected("see /w/repo/, then", &["/w/repo"]), "see ., then");
    assert_eq!(projected("at /w/repo/; done", &["/w/repo"]), "at .; done");
    assert_eq!(projected("(in /w/repo/)", &["/w/repo"]), "(in .)");
    // Mid-string, `<root>/` before whitespace names the root, so prose
    // and command routes stay runnable from the repository root.
    assert_eq!(projected("in /w/repo/ now", &["/w/repo"]), "in . now");
    assert_eq!(
        projected("cd /w/repo/ && make", &["/w/repo"]),
        "cd . && make"
    );
    assert_eq!(
        projected("ripr check --root /w/repo/ check", &["/w/repo"]),
        "ripr check --root . check"
    );
    assert_eq!(
        projected("open /w/repo/ artifacts/after.json", &["/w/repo"]),
        "open . artifacts/after.json"
    );
    assert_eq!(projected("in /w/repo/ ", &["/w/repo"]), "in . ");
    assert_eq!(projected("see /w/repo, then", &["/w/repo"]), "see ., then");
    assert_eq!(projected("see /w/repo; x", &["/w/repo"]), "see .; x");
}

#[test]
fn root_projection_rewrites_object_keys() {
    let spellings = root_spellings(&["/w/repo".to_string()]);
    let mut value = json!({"/w/repo/a.json": {"/w/repo": "/w/repo/b"}});
    project_root_relative_with(&mut value, &spellings);
    assert_eq!(value, json!({"a.json": {".": "b"}}));
}

#[test]
fn route_limitation_present_only_with_routes() {
    assert!(route_projection_limitation(&[]).is_none());
    let routes = [json!({"argv": ["ripr"]})];
    let text = route_projection_limitation(&routes).unwrap_or_default();
    assert!(text.contains("repository root"), "{text}");
}

#[test]
fn root_projection_handles_globs_urls_verbatim_and_lookalikes() {
    // Drive letters are spliced in so fixture text carries no literal local path.
    let (up, lo) = ('C', 'c');
    assert_eq!(projected("see /w/repo/*.rs", &["/w/repo"]), "see *.rs");
    assert_eq!(projected("file:///w/repo/a.json", &["/w/repo"]), "a.json");
    assert_eq!(projected("//w/repo/a.json", &["/w/repo"]), "a.json");
    assert_eq!(
        projected(
            &format!("\\\\?\\{up}:\\w\\repo\\a.json"),
            &[format!("\\\\?\\{up}:\\w\\repo").as_str()]
        ),
        "a.json"
    );
    assert_eq!(
        projected(
            &format!("{up}:\\w\\repo\\a.json"),
            &[format!("\\\\?\\{up}:\\w\\repo").as_str()]
        ),
        "a.json"
    );
    assert_eq!(
        projected(
            &format!("{lo}:/w/repo/a.json"),
            &[format!("{up}:\\w\\repo").as_str()]
        ),
        "a.json"
    );
    assert_eq!(projected("/a/repo.bak/x", &["/a/repo"]), "/a/repo.bak/x");
    assert_eq!(projected("/a/repo-old/x", &["/a/repo"]), "/a/repo-old/x");
    assert_eq!(
        projected("/w/rép\u{00f8}/a.json", &["/w/rép\u{00f8}"]),
        "a.json"
    );
    assert_eq!(
        projected("/w/rép\u{00f8}s/a.json", &["/w/rép\u{00f8}"]),
        "/w/rép\u{00f8}s/a.json"
    );
}

#[test]
fn root_projection_rewrites_prose_and_backslash_spellings() {
    let up = 'C';
    assert_eq!(
        projected("failed at /w/repo: bad; see /w/repo/t.rs.", &["/w/repo"]),
        "failed at .: bad; see t.rs."
    );
    assert_eq!(projected("open /w/repo.", &["/w/repo"]), "open ..");
    assert_eq!(
        projected(
            &format!("{up}:\\w\\repo\\a\\b.json"),
            &[format!("{up}:\\w\\repo").as_str()]
        ),
        "a\\b.json"
    );
    assert_eq!(
        projected(
            &format!("{up}:/w/repo/a/b.json"),
            &[format!("{up}:\\w\\repo").as_str()]
        ),
        "a/b.json"
    );
}
use super::super::workspace::{CODE_ITEM_NOT_FOUND, CODE_STALE_SNAPSHOT};
use super::*;
use crate::analysis_outcome::{AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind};
use crate::domain::DiscriminatorShape;
use std::path::PathBuf;
use std::sync::Arc;

#[test]
fn unknown_attempt_remedy_leads_with_refresh_not_the_conditional_mention() {
    let value = unknown_attempt_identity("repair-attempt-x", true).value();
    assert_eq!(value["remedy"]["tool"], "ripr_refresh", "{value}");
    // The no-root variant states a real command and a retry.
    let rootless = unknown_attempt_identity("repair-attempt-x", false).value();
    assert_eq!(rootless["remedy"]["kind"], "command", "{rootless}");
    assert_eq!(rootless["remedy"]["retry_stated"], true, "{rootless}");
}

fn output(
    kind: AnalysisOutcomeKind,
    findings: &[crate::domain::Finding],
) -> Result<crate::app::CheckOutput, String> {
    let outcome = AnalysisOutcome::new(
        kind,
        Default::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            candidate_line_count: 2,
            probe_count: 2,
            finding_count: findings.len() as u64,
        },
        Vec::new(),
    )?;
    Ok(crate::app::CheckOutput {
        value_origins: Default::default(),
        schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
        harness_projections: Vec::new(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Draft,
        root: PathBuf::from("."),
        base: None,
        analysis_outcome: Some(outcome),
        summary: crate::domain::Summary::default(),
        findings: findings.to_vec(),
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    })
}

pub(in crate::mcp) fn session_with(
    findings: &[crate::domain::Finding],
    root_identity: &str,
) -> Result<WorkspaceSession, String> {
    let output = output(AnalysisOutcomeKind::CompleteWithFindings, findings)?;
    let snapshot = super::super::workspace::Snapshot::from_output(&output, Some(root_identity))
        .map_err(|failure| failure.detail)?;
    Ok(WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: Default::default(),
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    })
}

/// #13196: the post-edit re-check keeps the snapshot's explicit base, so
/// following it re-analyses the same scope; a default-branch snapshot keeps
/// the base-less route.
#[test]
fn verify_after_editing_tests_retains_the_selected_base() -> Result<(), String> {
    let default = verify_after_editing_tests(None);
    if default["mcp"]["arguments"] != json!({ "source": "worktree" }) {
        return Err(format!("default route changed: {default}"));
    }
    let based = verify_after_editing_tests(Some("abc123~1"));
    if based["mcp"]["tool"] != "ripr_refresh"
        || based["mcp"]["arguments"] != json!({ "source": "worktree", "base": "abc123~1" })
    {
        return Err(format!("explicit base was dropped: {based}"));
    }
    Ok(())
}

/// Audit finding 1/6: one terminal refusal reason maps to exactly one
/// machine-readable next step, and an already-gripped *weak* item is a
/// test-by-hand route while an *exposed* one is nothing to do. Only the
/// by-hand route carries the verify route.
#[test]
fn refusal_next_maps_each_reason_to_one_route() -> Result<(), String> {
    let check_route = |reason: &str, class: &str, kind: &str, verify: bool| {
        let next = refusal_next(reason, class, "gap:x", None, None, None, None);
        if next["kind"] != kind
            || next["reason"] != reason
            || next["after_editing_tests"].is_null() == verify
        {
            return Err(format!("{reason}/{class} must route as {kind}: {next}"));
        }
        Ok(())
    };
    check_route("seam_already_gripped", "exposed", "nothing_to_do", false)?;
    check_route(
        "seam_already_gripped",
        "weakly_exposed",
        "write_test_by_hand",
        true,
    )?;
    check_route(
        "seam_not_found",
        "infection_unknown",
        "write_test_by_hand",
        true,
    )?;
    check_route(
        "seam_gate_refused",
        "weakly_exposed",
        "write_test_by_hand",
        true,
    )?;
    check_route(
        "seam_inventory_truncated",
        "weakly_exposed",
        "change_policy",
        false,
    )?;
    check_route(
        "worktree_source_not_committed",
        "weakly_exposed",
        "commit_then_refresh",
        false,
    )?;
    check_route(
        "something_new",
        "weakly_exposed",
        "await_producer_fact",
        false,
    )?;
    let by_hand = refusal_next(
        "seam_not_found",
        "weakly_exposed",
        "gap:x",
        None,
        None,
        None,
        None,
    );
    if by_hand["mcp"]["arguments"]["canonical_id"] != "gap:x"
        || by_hand["after_editing_tests"]["mcp"]["arguments"]["source"] != "worktree"
    {
        return Err(format!(
            "by-hand route lost its gap or verify route: {by_hand}"
        ));
    }
    Ok(())
}

/// #11622: `seam_not_found` and `seam_ambiguous` carry the manual stub
/// route the shared resolver named; no other reason does, a missing route
/// stays absent, and a path needing shell quoting names no command.
#[test]
fn refusal_next_carries_the_stub_route_only_for_unbound_seams() -> Result<(), String> {
    let route = ("src/pricing.rs".to_string(), 88_usize, "predicate");
    for reason in ["seam_not_found", "seam_ambiguous"] {
        let next = refusal_next(
            reason,
            "weakly_exposed",
            "gap:x",
            Some(&route),
            None,
            None,
            None,
        );
        if next["stub_route"]["command"]
            != "ripr agent stub --at src/pricing.rs:88 --kind predicate"
            || next["kind"] != "write_test_by_hand"
        {
            return Err(format!("{reason} lost the stub route: {next}"));
        }
    }
    for reason in [
        "seam_already_gripped",
        "seam_inventory_truncated",
        "something_new",
    ] {
        let next = refusal_next(
            reason,
            "weakly_exposed",
            "gap:x",
            Some(&route),
            None,
            None,
            None,
        );
        if next.get("stub_route").is_some() {
            return Err(format!("{reason} must not name a stub route: {next}"));
        }
    }
    if refusal_next(
        "seam_gate_refused",
        "weakly_exposed",
        "gap:x",
        Some(&route),
        None,
        None,
        None,
    )
    .get("stub_route")
    .is_some()
    {
        return Err("seam_gate_refused without --was must not carry stub_route".into());
    }
    let gated = refusal_next(
        "seam_gate_refused",
        "infection_unknown",
        "gap:x",
        Some(&route),
        None,
        Some("10 <= value"),
        None,
    );
    let expected = crate::app::FindingNavigation::legacy().stub_command(
        "src/pricing.rs",
        88,
        "predicate",
        Some("10 <= value"),
    );
    if gated["stub_route"]["command"] != expected {
        return Err(format!(
            "seam_gate_refused must carry --was when the snapshot has it: wanted {expected:?}, got {:?}",
            gated["stub_route"]["command"]
        ));
    }
    if refusal_next(
        "seam_not_found",
        "weakly_exposed",
        "gap:x",
        None,
        None,
        None,
        None,
    )
    .get("stub_route")
    .is_some()
    {
        return Err("no resolver route means no stub_route".into());
    }
    let spaced = ("src/my file.rs".to_string(), 3_usize, "predicate");
    if refusal_next(
        "seam_not_found",
        "weakly_exposed",
        "gap:x",
        Some(&spaced),
        None,
        None,
        None,
    )
    .get("stub_route")
    .is_some()
    {
        return Err("a path needing quoting must not name a command".into());
    }
    Ok(())
}

/// #22115: a refusal stub route carries `--was` with the same quoting as check.
#[test]
fn refusal_next_appends_was_with_shell_quoting() -> Result<(), String> {
    let route = ("src/lib.rs".to_string(), 2_usize, "predicate");
    let was = "label == \"alpha\"";
    let next = refusal_next(
        "seam_not_found",
        "weakly_exposed",
        "gap:x",
        Some(&route),
        None,
        Some(was),
        None,
    );
    let command = next["stub_route"]["command"]
        .as_str()
        .ok_or_else(|| format!("missing command: {next}"))?;
    let expected = crate::app::FindingNavigation::legacy().stub_command(
        "src/lib.rs",
        2,
        "predicate",
        Some(was),
    );
    if command != expected {
        return Err(format!("wanted {expected:?}, got {command:?}"));
    }
    Ok(())
}

/// An ambiguous `--at` line names the changed seam's own id, the same
/// selector `ripr repair` prints; a missing id keeps the location form.
#[test]
fn refusal_next_names_the_seam_id_when_the_line_is_ambiguous() -> Result<(), String> {
    let route = ("src/pricing.rs".to_string(), 88_usize, "predicate");
    let named = refusal_next(
        "seam_ambiguous",
        "weakly_exposed",
        "gap:x",
        Some(&route),
        Some("seam:src/pricing.rs:88:retries"),
        None,
        None,
    );
    if named["stub_route"]["command"] != "ripr agent stub --seam-id seam:src/pricing.rs:88:retries"
    {
        return Err(format!("seam id not named: {named}"));
    }
    let located = refusal_next(
        "seam_ambiguous",
        "weakly_exposed",
        "gap:x",
        Some(&route),
        None,
        None,
        None,
    );
    if located["stub_route"]["command"] != "ripr agent stub --at src/pricing.rs:88 --kind predicate"
    {
        return Err(format!("location form lost: {located}"));
    }
    // An id that needs quoting names no command, never the ambiguous
    // `--at` form it replaced.
    let unsafe_id = refusal_next(
        "seam_ambiguous",
        "weakly_exposed",
        "gap:x",
        Some(&route),
        Some("seam id; rm"),
        None,
        None,
    );
    if unsafe_id.get("stub_route").is_some() {
        return Err(format!("unquotable id must drop the route: {unsafe_id}"));
    }
    Ok(())
}

/// #11978: a route for another line's gap says so; the finding's own gap,
/// and a seam-id command, carry no `at_target`.
#[test]
fn refusal_next_marks_a_stub_route_for_another_line() -> Result<(), String> {
    let route = ("src/pricing.rs".to_string(), 91_usize, "predicate");
    let next = |id, requested| {
        let next = refusal_next(
            "seam_not_found",
            "weakly_exposed",
            "gap:x",
            Some(&route),
            id,
            None,
            None,
        );
        mark_stub_target(next, requested, id, Some(&route))
    };
    let other = next(None, Some(88));
    if other["stub_route"]["at_target"] != json!({ "requested_line": 88, "nearest_line": 91 }) {
        return Err(format!("other line not marked: {other}"));
    }
    for own in [next(None, None), next(Some("seam:abc"), Some(88))] {
        if own["stub_route"].get("command").is_none()
            || own["stub_route"].get("at_target").is_some()
        {
            return Err(format!("own gap must not be marked: {own}"));
        }
    }
    Ok(())
}

/// #11622: a terminal static limit replaces the test-by-hand and verify
/// routes with the limitation read; without it the same reason keeps the
/// ordinary route.
#[test]
fn refusal_next_marks_a_terminal_static_limit() -> Result<(), String> {
    let limit = json!({ "kind": "unsupported_syntax", "reason": "r", "recovery": "s" });
    let route = ("src/pricing.rs".to_string(), 88_usize, "predicate");
    let terminal = refusal_next(
        "seam_not_found",
        "infection_unknown",
        "gap:x",
        Some(&route),
        None,
        None,
        Some(&limit),
    );
    if terminal["kind"] != "terminal_static_limit"
        || terminal["static_limit"] != limit
        || terminal["mcp"]["tool"] != "ripr_get_top_limitation"
        || terminal["mcp"]["arguments"]["canonical_id"] != "gap:x"
        || !terminal["after_editing_tests"].is_null()
        || terminal.get("stub_route").is_some()
    {
        return Err(format!("terminal marker drifted: {terminal}"));
    }
    // Scope: the two reasons with their own real routes are unchanged for a
    // limited predicate item, as is nothing_to_do.
    for (reason, kind) in [
        ("seam_inventory_truncated", "change_policy"),
        ("worktree_source_not_committed", "commit_then_refresh"),
    ] {
        let next = refusal_next(
            reason,
            "infection_unknown",
            "gap:x",
            None,
            None,
            None,
            Some(&limit),
        );
        if next["kind"] != kind || next.get("static_limit").is_some() {
            return Err(format!("{reason} must keep its own route: {next}"));
        }
    }
    for reason in ["seam_gate_refused", "seam_ambiguous", "static_limitation"] {
        let next = refusal_next(
            reason,
            "infection_unknown",
            "gap:x",
            None,
            None,
            None,
            Some(&limit),
        );
        if next["kind"] != "terminal_static_limit" {
            return Err(format!("{reason} must carry the marker: {next}"));
        }
    }
    let ordinary = refusal_next(
        "seam_not_found",
        "infection_unknown",
        "gap:x",
        None,
        None,
        None,
        None,
    );
    if ordinary["kind"] != "write_test_by_hand" || ordinary.get("static_limit").is_some() {
        return Err(format!("no limit must keep the ordinary route: {ordinary}"));
    }
    Ok(())
}

#[test]
fn superseded_tombstones_stay_capped_for_long_sessions() -> Result<(), String> {
    // Tombstone eviction needs no snapshot: build the session shell
    // directly instead of a findings-bearing fixture.
    let mut session = WorkspaceSession {
        in_flight: false,
        last_good: None,
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: Default::default(),
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    };
    for index in 0..MAX_SUPERSEDED_TOMBSTONES + 10 {
        session.insert_superseded_tombstone(
            format!("repair-attempt-{index:04}"),
            "snapshot-old".to_string(),
        );
    }
    if session.superseded_attempts.len() != MAX_SUPERSEDED_TOMBSTONES {
        return Err(format!(
            "tombstone map grew past its cap: {}",
            session.superseded_attempts.len()
        ));
    }
    Ok(())
}

#[test]
fn tombstone_eviction_drops_oldest_first_and_reads_fail_closed() -> Result<(), String> {
    // Past the cap, the oldest tombstones go first (#6291): a recent
    // supersede keeps its typed reads, while an evicted MCP-only id
    // reads attempt_not_found on both the attempt and receipt routes.
    // Ids sort reverse to insertion order on purpose, so digest order
    // cannot masquerade as age order.
    let mut session = WorkspaceSession {
        in_flight: false,
        last_good: None,
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: Default::default(),
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    };
    let tombstone_wire = |n: usize| format!("repair-attempt-{n:024x}");
    let total = MAX_SUPERSEDED_TOMBSTONES + 10;
    for index in 0..total {
        session
            .insert_superseded_tombstone(tombstone_wire(total - index), "snapshot-old".to_string());
    }
    let oldest_evicted = tombstone_wire(total);
    let newest_kept = tombstone_wire(1);
    if session.superseded_attempts.contains_key(&oldest_evicted) {
        return Err("the oldest tombstone must be evicted first".to_string());
    }
    if !session.superseded_attempts.contains_key(&newest_kept) {
        return Err("the newest tombstone must survive the cap".to_string());
    }
    match session.repair_attempt_document(&oldest_evicted, None, None) {
        Err(failure) if failure.code == CODE_ATTEMPT_NOT_FOUND => {}
        Err(failure) => {
            return Err(format!(
                "evicted attempt must read attempt_not_found, got: {}",
                failure.code
            ));
        }
        Ok(value) => {
            return Err(format!("evicted attempt must not read a document: {value}"));
        }
    }
    let oldest_receipt = super::receipt_id_for_test_wire(&oldest_evicted)?;
    match session.receipt_status_document(&oldest_receipt, None, None) {
        Err(failure) if failure.code == CODE_ATTEMPT_NOT_FOUND => {}
        Err(failure) => {
            return Err(format!(
                "evicted receipt must read attempt_not_found, got: {}",
                failure.code
            ));
        }
        Ok(value) => {
            return Err(format!("evicted receipt must not read a document: {value}"));
        }
    }
    match session.repair_attempt_document(&newest_kept, None, None) {
        Err(failure) if failure.code == "superseded" => {}
        Err(failure) => {
            return Err(format!(
                "newest tombstone must stay superseded, got: {}",
                failure.code
            ));
        }
        Ok(value) => {
            return Err(format!(
                "superseded attempt must not read a document: {value}"
            ));
        }
    }
    let newest_receipt = super::receipt_id_for_test_wire(&newest_kept)?;
    match session.receipt_status_document(&newest_receipt, None, None) {
        Err(failure) if failure.code == "superseded" => {}
        Err(failure) => {
            return Err(format!(
                "newest receipt must stay superseded, got: {}",
                failure.code
            ));
        }
        Ok(value) => {
            return Err(format!(
                "superseded receipt must not read a document: {value}"
            ));
        }
    }
    Ok(())
}

fn unique_test_dir(name: &str) -> Result<PathBuf, String> {
    let suffix = crate::testing::unique_temp_suffix();
    Ok(crate::testing::fixture_temp_dir().join(format!("ripr-mcp-repair-{name}-{suffix}")))
}

#[test]
fn complete_route_creates_one_replay_resistant_attempt() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let first = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    if first
        .pointer("/repair_packet_ready")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Err(format!("the complete route must prepare a packet: {first}"));
    }
    let attempt_id = first
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "the prepared packet lost its attempt identity".to_string())?;
    if !attempt_id.starts_with("repair-attempt-") {
        return Err(format!(
            "attempt id drifted from the shared grammar: {attempt_id}"
        ));
    }
    if first.pointer("/attempt/state").and_then(Value::as_str) != Some("awaiting_edit") {
        return Err("a fresh transaction must await the external edit".to_string());
    }
    let surface = first
        .pointer("/allowed_edit_surface/0")
        .and_then(Value::as_str)
        .ok_or_else(|| "the ready packet lost its allowed edit surface".to_string())?;
    if surface != "tests/checkout.rs" {
        return Err(format!("allowed edit surface drifted: {surface}"));
    }
    let second = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    if second != first {
        return Err("repeated prepare must replay the identical document".to_string());
    }
    if session.repairs.len() != 1 {
        return Err(format!(
            "repeated prepare must not create a second transaction: {}",
            session.repairs.len()
        ));
    }
    Ok(())
}

/// #15244: a ready item that cannot be mapped to a seam cannot rule out a
/// durable attempt, so a store-aware prepare refuses instead of creating a
/// session attempt; without a store the session route is unchanged.
#[test]
fn store_aware_prepare_fails_closed_when_the_item_has_no_seam_binding() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let root = unique_test_dir("store-aware")?;
    let refused =
        session.prepare_repair_with_store("gap:test:1", None, Some("root:sha256:a"), Some(&root));
    let failure = refused.err().ok_or("a store-aware prepare must refuse")?;
    assert_eq!(failure.code, super::super::workspace::CODE_NO_SNAPSHOT);
    if !session.repairs.is_empty() {
        return Err("a refusal must not create a session transaction".to_string());
    }
    let created = session
        .prepare_repair_with_store("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    assert_eq!(created["attempt"]["origin"], "mcp_session");
    Ok(())
}

/// #15244: the store answer may be read off the session lock, so the
/// last step revalidates the admitted snapshot before it replays or
/// creates anything, and only a matching answer decides the outcome.
#[test]
fn checked_prepare_binds_the_durable_answer_to_its_admitted_snapshot() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let current = session
        .last_good
        .as_ref()
        .map(|snapshot| snapshot.snapshot_id.clone())
        .ok_or("fixture lost its snapshot")?;
    let check = |snapshot_id: &str, reading| DurableCheck {
        snapshot_id: snapshot_id.to_string(),
        reading,
        custody_notes: Vec::new(),
        cli_start: None,
        cli_gap_route: None,
    };
    let root = Some("root:sha256:a");
    // A snapshot replaced during the store read refuses stale.
    let stale = session
        .prepare_repair_checked(
            "gap:test:1",
            None,
            root,
            Some(check("snapshot:replaced", DurableReading::Read(None))),
        )
        .err()
        .ok_or("an answer for another snapshot must refuse")?;
    assert_eq!(stale.code, CODE_STALE_SNAPSHOT);
    assert_eq!(stale.data["current_snapshot_id"], current.as_str());
    // A ready item whose store was never asked refuses too.
    let unchecked = session
        .prepare_repair_checked(
            "gap:test:1",
            None,
            root,
            Some(check(&current, DurableReading::NotNeeded)),
        )
        .err()
        .ok_or("an unchecked store must refuse a ready item")?;
    assert_eq!(unchecked.code, CODE_ATTEMPT_INVALID);
    // A live durable attempt is disclosed, not rivalled.
    let disclosed = session
        .prepare_repair_checked(
            "gap:test:1",
            None,
            root,
            Some(check(
                &current,
                DurableReading::Read(Some(crate::app::task_first::ReusableAttempt {
                    attempt_id: "repair-attempt:durable".to_string(),
                    next_command: String::new(),
                })),
            )),
        )
        .map_err(|failure| failure.detail)?;
    assert_eq!(
        disclosed["existing_attempt"]["attempt_id"],
        "repair-attempt:durable"
    );
    assert_eq!(disclosed["repair_packet_ready"], false);
    if !session.repairs.is_empty() {
        return Err("no refusal or disclosure may create a session transaction".to_string());
    }
    // Control: the current snapshot with no durable attempt creates one.
    let created = session
        .prepare_repair_checked(
            "gap:test:1",
            None,
            root,
            Some(check(&current, DurableReading::Read(None))),
        )
        .map_err(|failure| failure.detail)?;
    assert_eq!(created["attempt"]["origin"], "mcp_session");
    assert_eq!(session.repairs.len(), 1);
    Ok(())
}

#[test]
fn missing_producer_facts_never_create_a_misleading_attempt() -> Result<(), String> {
    // #5268: no canonical gap and no producer-named missing discriminator
    // is the unpopulated-language-producer state, so the negative
    // document must name that condition (the same evaluation the gap
    // document's readiness block serves), never claim the producer failed
    // to establish a discriminator its own availability block contradicts.
    let mut no_discriminator = super::super::gaps::test_finding()?;
    no_discriminator.canonical_gap = None;
    let mut session = session_with(&[no_discriminator], "root:sha256:a")?;
    let document = session
        .prepare_repair("finding:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    if document
        .pointer("/repair_packet_ready")
        .and_then(Value::as_bool)
        != Some(false)
    {
        return Err(format!(
            "ineligible item must not prepare a packet: {document}"
        ));
    }
    if document.pointer("/attempt") != Some(&Value::Null) {
        return Err("ineligible item must not create an attempt".to_string());
    }
    if document
        .pointer("/ineligibility/reason")
        .and_then(Value::as_str)
        != Some("discriminator_not_populated_for_language")
    {
        return Err(format!("ineligibility lost its typed reason: {document}"));
    }
    if !session.repairs.is_empty() {
        return Err("no transaction may exist after an ineligible prepare".to_string());
    }
    // The producer fact is read from committed source and tests: neither
    // the recovery prose nor the machine-readable route may send the agent
    // to a `ripr_refresh` of unchanged input, which cannot change it.
    let recovery = document
        .pointer("/recovery")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if recovery.starts_with("re-run ripr_refresh")
        || !recovery.contains("unchanged tree returns the same refusal")
    {
        return Err(format!("recovery offers a futile refresh: {recovery}"));
    }
    if document.pointer("/next/kind").and_then(Value::as_str) != Some("await_producer_fact")
        || document.pointer("/next/mcp/tool").and_then(Value::as_str) != Some("ripr_get_gap")
    {
        return Err(format!("next route offers a futile refresh: {document}"));
    }
    Ok(())
}

/// A weakly exposed finding naming its missing discriminator over a weak,
/// high-confidence direct test is ready, its packet names that weak test
/// as the one allowed edit file and says so honestly.
#[test]
fn weak_repair_target_prepares_a_packet_naming_the_weak_test() -> Result<(), String> {
    let mut weak = super::super::gaps::test_finding()?;
    weak.activation
        .missing_discriminators
        .push(crate::domain::MissingDiscriminatorFact {
            value: "total == 10000".to_string(),
            reason: "boundary not asserted".to_string(),
            flow_sink: None,
            shape: crate::domain::DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });
    weak.related_tests[0].oracle_strength = crate::domain::OracleStrength::Weak;
    let mut session = session_with(&[weak], "root:sha256:a")?;
    let packet = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    if packet.pointer("/repair_packet_ready") != Some(&Value::Bool(true))
        || packet
            .pointer("/allowed_edit_surface/0")
            .and_then(Value::as_str)
            != Some("tests/checkout.rs")
        || packet
            .pointer("/fix_site/oracle_strength")
            .and_then(Value::as_str)
            != Some("weak")
        || !packet
            .pointer("/fix_site/established_by")
            .and_then(Value::as_str)
            .is_some_and(|text| {
                text.contains("without pinning the named missing discriminator")
                    && !text.contains("extend")
            })
    {
        return Err(format!("weak repair target packet is wrong: {packet}"));
    }
    Ok(())
}

#[test]
fn producer_named_missing_discriminator_on_a_non_weak_class_keeps_its_typed_refusal()
-> Result<(), String> {
    // The unpopulated state must not swallow the honest actionable
    // refusal: a producer that names the missing discriminator still
    // answers `missing_discriminator`.
    // A non-weak class: on a weakly exposed finding the named value is
    // the repair target and no longer refuses (#8717).
    let mut named_missing = super::super::gaps::test_finding()?;
    named_missing.class = crate::domain::ExposureClass::ReachableUnrevealed;
    named_missing.canonical_gap = None;
    named_missing
        .activation
        .missing_discriminators
        .push(crate::domain::MissingDiscriminatorFact {
            value: "total == 10000".to_string(),
            reason: "boundary not asserted".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });
    let mut session = session_with(&[named_missing], "root:sha256:a")?;
    let document = session
        .prepare_repair("finding:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    if document
        .pointer("/ineligibility/reason")
        .and_then(Value::as_str)
        != Some("missing_discriminator")
    {
        return Err(format!(
            "a producer-named missing discriminator must stay the typed refusal: {document}"
        ));
    }
    // #11213: the refusal carries the finding's own guidance (the fields
    // ripr_get_gap serves) so no second call is needed to learn the fix.
    let guidance = document
        .get("finding_guidance")
        .ok_or_else(|| format!("refusal lost finding_guidance: {document}"))?;
    if guidance.pointer("/gap_route/tool").and_then(Value::as_str) != Some("ripr_get_gap")
        || guidance
            .pointer("/gap_route/arguments/canonical_id")
            .is_none()
        || guidance.get("missing").is_none()
        || guidance.get("recommended_next_step").is_none()
    {
        return Err(format!("guidance incomplete: {guidance}"));
    }
    if !document["recovery"]
        .as_str()
        .is_some_and(|r| r.contains("finding_guidance") || r.contains("producer"))
    {
        return Err(format!("recovery must point at the guidance: {document}"));
    }
    Ok(())
}

#[test]
fn static_limited_finding_refuses_as_static_limitation() -> Result<(), String> {
    // A finding whose canonical gap the producer withheld behind its own
    // typed static limitation refuses as `static_limitation` — the
    // per-finding limitation, not language-wide non-population — in the
    // negative repair document as well as the gap readiness block.
    let mut limited = super::super::gaps::test_finding()?;
    limited.canonical_gap = None;
    limited.missing = Vec::new();
    limited.language = Some(crate::domain::LanguageId::Python);
    limited.static_limit_kind = Some(crate::domain::StaticLimitKind::UnsupportedSyntax);
    let mut session = session_with(&[limited], "root:sha256:a")?;
    let document = session
        .prepare_repair("finding:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    if document
        .pointer("/repair_packet_ready")
        .and_then(Value::as_bool)
        != Some(false)
    {
        return Err(format!(
            "a static-limited finding must stay fail-closed: {document}"
        ));
    }
    if document
        .pointer("/ineligibility/reason")
        .and_then(Value::as_str)
        != Some("static_limitation")
    {
        return Err(format!(
            "a static-limited finding must refuse as static_limitation: {document}"
        ));
    }
    Ok(())
}

/// #11622 wiring: through the real `prepare_repair` refusal, a limited
/// `infection_unknown` predicate item carries the marker, an outer
/// recovery that does not say to refresh, and the same item without the
/// predicate family keeps the ordinary document.
#[test]
fn prepare_repair_refusal_carries_the_terminal_static_limit_marker() -> Result<(), String> {
    let mut limited = super::super::gaps::test_finding()?;
    limited.canonical_gap = None;
    limited.missing = Vec::new();
    limited.class = crate::domain::ExposureClass::InfectionUnknown;
    limited.probe.family = crate::domain::ProbeFamily::Predicate;
    limited.static_limit_kind = Some(crate::domain::StaticLimitKind::UnsupportedSyntax);
    let mut session = session_with(&[limited.clone()], "root:sha256:a")?;
    let document = session
        .prepare_repair("finding:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    let recovery = document["recovery"].as_str().unwrap_or_default();
    if document["next"]["kind"] != "terminal_static_limit"
        || document["next"]["static_limit"]["kind"] != "unsupported_syntax"
        || document["repair_packet_ready"] != false
        || recovery.contains("re-run ripr_refresh")
        || !recovery.contains("ripr_get_top_limitation")
    {
        return Err(format!("terminal wiring drifted: {document}"));
    }
    limited.probe.family = crate::domain::ProbeFamily::ReturnValue;
    let mut other = session_with(&[limited], "root:sha256:a")?;
    let ordinary = other
        .prepare_repair("finding:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    if ordinary["next"]["kind"] == "terminal_static_limit" {
        return Err(format!(
            "a non-predicate item must not be terminal: {ordinary}"
        ));
    }
    Ok(())
}

/// #15240: a ready item with no bound seam is still custody-checked over
/// its own and fix-site files; unchanged bytes still prepare (control).
#[test]
fn ready_unbound_item_is_refused_when_its_files_changed() -> Result<(), String> {
    let dir = unique_test_dir("unbound-stale")?;
    std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
    let src = dir.join("src/lib.rs");
    let test_file = dir.join("tests/checkout.rs");
    std::fs::write(&src, b"fn a() {}\n").map_err(|e| e.to_string())?;
    std::fs::write(&test_file, b"fn t() {}\n").map_err(|e| e.to_string())?;
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let snapshot = session
        .last_good
        .as_mut()
        .and_then(Arc::get_mut)
        .ok_or("fixture snapshot must be uniquely owned")?;
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(Path::new("src/lib.rs"), Some(b"fn a() {}\n"));
    consumed.record(Path::new("tests/checkout.rs"), Some(b"fn t() {}\n"));
    snapshot.card_producers = Some(super::super::repair_card::SnapshotCardProducers {
        repository_head: "head".to_string(),
        bindings: Vec::new(),
        candidate_seams: Vec::new(),
        completeness: super::super::repair_admission::InventoryCompleteness::Complete,
        config: crate::config::RiprConfig::default(),
        consumed_sources: consumed,
    });
    let control = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir))
        .map_err(|failure| format!("unchanged unbound item must prepare: {}", failure.detail))?;
    if control
        .pointer("/repair_packet_ready")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Err(format!("control must be ready: {control}"));
    }
    for (path, label) in [(&src, "item file"), (&test_file, "fix-site file")] {
        let original = std::fs::read(path).map_err(|e| e.to_string())?;
        std::fs::write(path, b"fn changed() {}\n").map_err(|e| e.to_string())?;
        let result = session.prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir));
        std::fs::write(path, original).map_err(|e| e.to_string())?;
        match result {
            Err(failure) if failure.code == CODE_STALE_SNAPSHOT => {}
            other => return Err(format!("{label}: changed file must be stale: {other:?}")),
        }
    }
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(())
}

/// #21582: an item with no bound seam compares its related test files too.
/// One that is neither the item file nor the fix site, edited after the
/// snapshot, refuses the evidence read and prepare; a related test file the
/// snapshot holds no digest for reads `not_checked` and is never refused.
#[test]
fn unbound_item_is_refused_when_a_related_test_file_changed() -> Result<(), String> {
    let dir = unique_test_dir("unbound-related-test")?;
    std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
    let other = dir.join("tests/other.rs");
    std::fs::write(dir.join("src/lib.rs"), b"fn a() {}\n").map_err(|e| e.to_string())?;
    std::fs::write(dir.join("tests/checkout.rs"), b"fn t() {}\n").map_err(|e| e.to_string())?;
    std::fs::write(&other, b"fn o() {}\n").map_err(|e| e.to_string())?;
    let build = |capture_other: bool| -> Result<WorkspaceSession, String> {
        let mut finding = super::super::gaps::test_finding()?;
        let mut second = finding.related_tests[0].clone();
        second.name = "other_totals".to_string();
        second.file = std::path::PathBuf::from("tests/other.rs");
        finding.related_tests.push(second);
        let mut session = session_with(&[finding], "root:sha256:a")?;
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture snapshot must be uniquely owned")?;
        let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
        consumed.record(Path::new("src/lib.rs"), Some(b"fn a() {}\n"));
        consumed.record(Path::new("tests/checkout.rs"), Some(b"fn t() {}\n"));
        if capture_other {
            consumed.record(Path::new("tests/other.rs"), Some(b"fn o() {}\n"));
        }
        snapshot.card_producers = Some(super::super::repair_card::SnapshotCardProducers {
            repository_head: "head".to_string(),
            bindings: Vec::new(),
            candidate_seams: Vec::new(),
            completeness: super::super::repair_admission::InventoryCompleteness::Complete,
            config: crate::config::RiprConfig::default(),
            consumed_sources: consumed,
        });
        super::record_uncompared_sources(&dir, snapshot);
        Ok(session)
    };
    let read = |session: &WorkspaceSession| {
        session.require_item_sources_unchanged(Some(&dir), "gap:test:1", None, "gap evidence")
    };
    let uncompared = |session: &WorkspaceSession| -> Result<Option<PathBuf>, String> {
        let snapshot = session
            .last_good
            .as_ref()
            .ok_or("fixture lost its snapshot")?;
        let item = snapshot.items.first().ok_or("fixture lost its item")?;
        // Fixture construction: the fix site is not the edited file.
        if item
            .repair_readiness
            .fix_site
            .as_ref()
            .is_some_and(|site| site.file.contains("other"))
        {
            return Err("the fix site must not be tests/other.rs".to_string());
        }
        Ok(snapshot.uncompared_source(item).map(Path::to_path_buf))
    };

    let mut captured = build(true)?;
    if let Some(path) = uncompared(&captured)? {
        return Err(format!("every file is captured, got {}", path.display()));
    }
    read(&captured).map_err(|failure| format!("unchanged files must serve: {}", failure.detail))?;
    captured
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir))
        .map_err(|failure| format!("unchanged files must prepare: {}", failure.detail))?;
    std::fs::write(&other, b"fn changed() {}\n").map_err(|e| e.to_string())?;
    match read(&captured) {
        Err(failure)
            if failure.code == CODE_STALE_SNAPSHOT && failure.detail.contains("tests/other.rs") => {
        }
        other => return Err(format!("changed related test must be stale: {other:?}")),
    }
    match captured.prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir)) {
        Err(failure) if failure.code == CODE_STALE_SNAPSHOT => {}
        other => return Err(format!("prepare must refuse the same drift: {other:?}")),
    }

    // No digest for the related test file: said, not refused, even though
    // the file on disk differs from anything the snapshot could have read.
    let not_captured = build(false)?;
    if uncompared(&not_captured)?.as_deref() != Some(Path::new("tests/other.rs")) {
        return Err("an uncaptured related test file must read not_checked".to_string());
    }
    read(&not_captured)
        .map_err(|failure| format!("an uncaptured file is never refused: {}", failure.detail))?;
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(())
}

/// #21582: a finding keeps a bounded window of its related tests. An item
/// bound to no seam whose finding matched more rows than it kept cannot be
/// compared over the tests outside the window, so its reads say `not_checked`
/// and name the gap; with every matched row kept (control) they stay current.
#[test]
fn unbound_item_with_unlisted_related_tests_reads_not_checked() -> Result<(), String> {
    let dir = unique_test_dir("unlisted-related-tests")?;
    std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("src/lib.rs"), b"fn a() {}\n").map_err(|e| e.to_string())?;
    std::fs::write(dir.join("tests/checkout.rs"), b"fn t() {}\n").map_err(|e| e.to_string())?;
    let build = |matched: Option<usize>| -> Result<WorkspaceSession, String> {
        let mut finding = super::super::gaps::test_finding()?;
        finding.related_tests_matched_total = matched;
        let mut session = session_with(&[finding], "root:sha256:a")?;
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture snapshot must be uniquely owned")?;
        let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
        consumed.record(Path::new("src/lib.rs"), Some(b"fn a() {}\n"));
        consumed.record(Path::new("tests/checkout.rs"), Some(b"fn t() {}\n"));
        snapshot.card_producers = Some(super::super::repair_card::SnapshotCardProducers {
            repository_head: "head".to_string(),
            bindings: Vec::new(),
            candidate_seams: Vec::new(),
            completeness: super::super::repair_admission::InventoryCompleteness::Complete,
            config: crate::config::RiprConfig::default(),
            consumed_sources: consumed,
        });
        super::record_uncompared_sources(&dir, snapshot);
        Ok(session)
    };
    let currentness = |session: &WorkspaceSession| -> Result<String, String> {
        let document = session
            .get_gap("gap:test:1", None)
            .map_err(|failure| failure.detail)?;
        document
            .pointer("/item/source_currentness")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("the gap read lost its currentness: {document}"))
    };
    let limitation_names_it = |session: &WorkspaceSession| -> Result<bool, String> {
        let document = session
            .get_limitation("gap:test:1", None)
            .map_err(|failure| failure.detail)?;
        Ok(document["limitations"].as_array().is_some_and(|lines| {
            lines.iter().any(|line| {
                line.as_str().is_some_and(|line| {
                    line.contains("does not list (1 of 12 matched rows are kept")
                })
            })
        }))
    };

    let every_row_kept = build(None)?;
    // Fixture construction: one kept row, every file captured.
    let kept = every_row_kept
        .last_good
        .as_ref()
        .and_then(|snapshot| snapshot.findings.first())
        .map(|finding| finding.related_tests.len());
    if kept != Some(1) {
        return Err(format!("the fixture finding must keep one row: {kept:?}"));
    }
    if currentness(&every_row_kept)? != "candidate_current" || limitation_names_it(&every_row_kept)?
    {
        return Err("an item whose every matched row is kept stays current".to_string());
    }

    let mut cut = build(Some(12))?;
    if currentness(&cut)? != "not_checked" {
        return Err("tests outside the kept window must read not_checked".to_string());
    }
    if !limitation_names_it(&cut)? {
        return Err("the limitation read must name the unlisted related tests".to_string());
    }
    // Said, not refused: the kept files are unchanged, so prepare serves and
    // carries the same line.
    let packet = cut
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir))
        .map_err(|failure| format!("unchanged kept files must prepare: {}", failure.detail))?;
    if !packet
        .to_string()
        .contains("does not list (1 of 12 matched rows")
    {
        return Err(format!("prepare must carry the same limitation: {packet}"));
    }
    // The rule itself: a bound item is compared through its seam, and a
    // finding that lists no row dropped them on purpose.
    assert_eq!(super::unlisted_related_rows(false, 8, 12), Some((8, 12)));
    assert_eq!(super::unlisted_related_rows(true, 8, 12), None);
    assert_eq!(super::unlisted_related_rows(false, 0, 3), None);
    assert_eq!(super::unlisted_related_rows(false, 8, 8), None);
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(())
}

/// #15240: the `not_verifiable` refusal is gated on readiness. A NOT-ready
/// Rust item whose item file and existing-test fix-site file have no
/// captured digest (empty consumed-source carrier) still returns its
/// honest negative document; the same uncaptured files on a ready item
/// refuse (control).
#[test]
fn not_ready_item_with_uncaptured_files_keeps_its_negative_document() -> Result<(), String> {
    let dir = unique_test_dir("not-ready-uncaptured")?;
    // Created so cleanup succeeds; no file is written: the carrier is empty.
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let build = |ready_finding: bool| -> Result<WorkspaceSession, String> {
        let mut finding = super::super::gaps::test_finding()?;
        if !ready_finding {
            finding.canonical_gap = None;
        }
        let mut session = session_with(&[finding], "root:sha256:a")?;
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture snapshot must be uniquely owned")?;
        for item in &mut snapshot.items {
            item.repair_readiness.fix_site = Some(super::super::gaps::RepairFixSite {
                test_name: "checkout_total".to_string(),
                file: "tests/checkout.rs".to_string(),
                line: 1,
                oracle: None,
                oracle_kind: "exact_value",
                oracle_strength: "strong",
                inline_test_module: None,
                new_test_kind: None,
            });
        }
        snapshot.card_producers = Some(super::super::repair_card::SnapshotCardProducers {
            repository_head: "head".to_string(),
            bindings: Vec::new(),
            candidate_seams: Vec::new(),
            completeness: super::super::repair_admission::InventoryCompleteness::Complete,
            config: crate::config::RiprConfig::default(),
            consumed_sources: crate::analysis::consumed_source::ConsumedRustSources::default(),
        });
        Ok(session)
    };
    let mut not_ready = build(false)?;
    let item = not_ready
        .last_good
        .as_ref()
        .and_then(|snapshot| snapshot.items.first())
        .ok_or("fixture lost its item")?;
    // Fixture construction: a Rust item that is not ready, with an
    // existing-test fix site, and no captured digest for either file.
    if item.repair_readiness.ready || !item.file.ends_with(".rs") {
        return Err(format!(
            "fixture must be a not-ready Rust item: ready={} file={}",
            item.repair_readiness.ready, item.file
        ));
    }
    let document = not_ready
        .prepare_repair("finding:test:1", None, Some("root:sha256:a"), Some(&dir))
        .map_err(|failure| {
            format!(
                "a not-ready item must not be refused as not_verifiable: {} {}",
                failure.code, failure.detail
            )
        })?;
    if document["repair_packet_ready"] != Value::Bool(false) || document["attempt"] != Value::Null {
        return Err(format!("not-ready item must stay negative: {document}"));
    }
    if !not_ready.repairs.is_empty() {
        return Err("a negative document must not create a transaction".to_string());
    }
    // Control: the same uncaptured files on a ready item fail closed.
    let mut ready = build(true)?;
    match ready.prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir)) {
        Err(failure)
            if failure.code == CODE_STALE_SNAPSHOT
                && failure.data["custody"] == "not_verifiable" => {}
        other => return Err(format!("ready uncaptured item must refuse: {other:?}")),
    }
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(())
}

/// #15240: a `./`-prefixed item file still matches its captured digest,
/// and a ready Rust item whose file has no captured digest is refused.
#[test]
fn unbound_item_with_dot_slash_file_is_checked_and_uncaptured_is_refused() -> Result<(), String> {
    let dir = unique_test_dir("unbound-dot")?;
    std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
    let src = dir.join("src/lib.rs");
    std::fs::write(&src, b"fn a() {}\n").map_err(|e| e.to_string())?;
    std::fs::write(dir.join("tests/checkout.rs"), b"fn t() {}\n").map_err(|e| e.to_string())?;
    let build = |capture_src: bool| -> Result<WorkspaceSession, String> {
        let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture snapshot must be uniquely owned")?;
        for item in &mut snapshot.items {
            item.file = format!("./{}", item.file);
        }
        let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
        if capture_src {
            consumed.record(Path::new("src/lib.rs"), Some(b"fn a() {}\n"));
        }
        consumed.record(Path::new("tests/checkout.rs"), Some(b"fn t() {}\n"));
        snapshot.card_producers = Some(super::super::repair_card::SnapshotCardProducers {
            repository_head: "head".to_string(),
            bindings: Vec::new(),
            candidate_seams: Vec::new(),
            completeness: super::super::repair_admission::InventoryCompleteness::Complete,
            config: crate::config::RiprConfig::default(),
            consumed_sources: consumed,
        });
        Ok(session)
    };
    let mut captured = build(true)?;
    captured
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir))
        .map_err(|failure| format!("unchanged ./ item must prepare: {}", failure.detail))?;
    std::fs::write(&src, b"fn changed() {}\n").map_err(|e| e.to_string())?;
    match captured.prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir)) {
        Err(failure) if failure.code == CODE_STALE_SNAPSHOT => {}
        other => {
            return Err(format!(
                "./ item with changed file must be stale: {other:?}"
            ));
        }
    }
    let mut uncaptured = build(false)?;
    match uncaptured.prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir)) {
        Err(failure) if failure.code == CODE_STALE_SNAPSHOT => {}
        other => return Err(format!("uncaptured ready item must be refused: {other:?}")),
    }
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(())
}

/// #15240: spelling variants (`./`, `.//`, and on Windows backslash
/// separators) of the item file and the fix-site file still hit their
/// captured digests; drift carries the current snapshot id; an
/// uncapturable ready Rust path (or an existing fix-site test with no
/// digest) refuses with a recovery that does not promise a refresh; a
/// non-Rust item and a proposed new test file disclose that custody was
/// not checked; on Unix a literal backslash stays a file-name byte.
#[test]
fn custody_normalizes_spellings_splits_refusals_and_discloses_gaps() -> Result<(), String> {
    let dir = unique_test_dir("custody-variants")?;
    std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
    let src = dir.join("src/lib.rs");
    let test_file = dir.join("tests/checkout.rs");
    std::fs::write(&src, b"fn a() {}\n").map_err(|e| e.to_string())?;
    std::fs::write(&test_file, b"fn t() {}\n").map_err(|e| e.to_string())?;
    let build = |item_file: &str,
                 fix_file: &str,
                 capture: &[(&str, &[u8])]|
     -> Result<WorkspaceSession, String> {
        let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture snapshot must be uniquely owned")?;
        for item in &mut snapshot.items {
            item.file = item_file.to_string();
            if let Some(site) = item.repair_readiness.fix_site.as_mut() {
                site.file = fix_file.to_string();
            }
        }
        let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
        for (path, bytes) in capture {
            consumed.record(Path::new(path), Some(bytes));
        }
        snapshot.card_producers = Some(super::super::repair_card::SnapshotCardProducers {
            repository_head: "head".to_string(),
            bindings: Vec::new(),
            candidate_seams: Vec::new(),
            completeness: super::super::repair_admission::InventoryCompleteness::Complete,
            config: crate::config::RiprConfig::default(),
            consumed_sources: consumed,
        });
        Ok(session)
    };
    let both: [(&str, &[u8]); 2] = [
        ("src/lib.rs", b"fn a() {}\n"),
        ("tests/checkout.rs", b"fn t() {}\n"),
    ];
    let prepare = |session: &mut WorkspaceSession| {
        session.prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir))
    };
    // Spelling variants of the item file and the fix-site file: control
    // prepares unchanged, then each is stale after an edit.
    let mut variants = vec![
        ("./src/lib.rs", "./tests/checkout.rs"),
        (".//src/lib.rs", "tests/checkout.rs"),
    ];
    if cfg!(windows) {
        variants.push(("src\\lib.rs", ".\\tests\\checkout.rs"));
    }
    for (item_file, fix_file) in variants {
        let mut session = build(item_file, fix_file, &both)?;
        prepare(&mut session)
            .map_err(|failure| format!("{item_file}: control must prepare: {}", failure.detail))?;
        let original = std::fs::read(&test_file).map_err(|e| e.to_string())?;
        std::fs::write(&test_file, b"fn changed() {}\n").map_err(|e| e.to_string())?;
        let result = prepare(&mut session);
        std::fs::write(&test_file, original).map_err(|e| e.to_string())?;
        match result {
            Err(failure)
                if failure.code == CODE_STALE_SNAPSHOT
                    && failure.recovery.contains("run ripr_refresh")
                    && failure.data.get("current_snapshot_id").is_some() => {}
            other => return Err(format!("{item_file}/{fix_file}: fix-site drift: {other:?}")),
        }
    }
    // Uncapturable ready Rust path: refused, but not as a refreshable drift.
    for bad in ["/abs/src/lib.rs", "../src/lib.rs"] {
        let mut session = build(bad, "tests/checkout.rs", &both)?;
        match prepare(&mut session) {
            Err(failure)
                if failure.code == CODE_STALE_SNAPSHOT
                    && !failure.recovery.contains("run ripr_refresh")
                    && failure.detail.contains(bad)
                    && failure.data.get("custody") == Some(&json!("not_verifiable")) => {}
            other => return Err(format!("{bad}: must refuse as not verifiable: {other:?}")),
        }
    }
    // Non-Rust item: prepares, and says custody was not checked.
    let mut session = build("app/pricing.py", "tests/checkout.rs", &both)?;
    // A refresh records at commit which files have no digest to compare.
    let snapshot = session
        .last_good
        .as_mut()
        .and_then(Arc::get_mut)
        .ok_or("fixture snapshot must be uniquely owned")?;
    super::record_uncompared_sources(&dir, snapshot);
    let packet = prepare(&mut session).map_err(|failure| failure.detail)?;
    let notes = packet["limitations"].to_string();
    if !notes.contains("source custody is not checked for `app/pricing.py`") {
        return Err(format!(
            "non-Rust item must disclose unchecked custody: {notes}"
        ));
    }
    // An existing fix-site test with no captured digest is refused: it is
    // the file the agent is told to extend.
    let mut session = build("src/lib.rs", "tests/new_test.rs", &both[..1])?;
    match prepare(&mut session) {
        Err(failure)
            if failure.code == CODE_STALE_SNAPSHOT
                && failure.detail.contains("tests/new_test.rs")
                && failure.data.get("custody") == Some(&json!("not_verifiable")) => {}
        other => {
            return Err(format!(
                "uncaptured existing fix site must refuse: {other:?}"
            ));
        }
    }
    // A proposed new test file with no captured digest is disclosed.
    let mut session = build("src/lib.rs", "tests/new_test.rs", &both[..1])?;
    for item in &mut session
        .last_good
        .as_mut()
        .and_then(Arc::get_mut)
        .ok_or("fixture snapshot must be uniquely owned")?
        .items
    {
        if let Some(site) = item.repair_readiness.fix_site.as_mut() {
            site.new_test_kind = Some("integration");
        }
    }
    let packet = prepare(&mut session).map_err(|failure| failure.detail)?;
    if !packet["limitations"]
        .to_string()
        .contains("source custody is not checked for the fix-site file `tests/new_test.rs`")
    {
        return Err(format!("uncaptured fix site must be disclosed: {packet}"));
    }
    // On Unix a rendered backslash is never a separator: `src\lib.rs` is
    // one file name with no captured digest, so it fails closed rather
    // than borrowing the digest of `src/lib.rs`.
    if cfg!(unix) {
        let mut session = build("src\\lib.rs", "tests/checkout.rs", &both)?;
        match prepare(&mut session) {
            Err(failure)
                if failure.code == CODE_STALE_SNAPSHOT
                    && failure.data.get("custody") == Some(&json!("not_verifiable")) => {}
            other => {
                return Err(format!(
                    "a Unix backslash file name must not fold to a separator: {other:?}"
                ));
            }
        }
    }
    // Rendered spellings convert to the native digest key once; the
    // shared check itself compares the native paths it is given.
    let session = build("src/lib.rs", "tests/checkout.rs", &both)?;
    let snapshot = session.last_good.as_ref().ok_or("snapshot")?;
    let producers = snapshot.card_producers.as_ref().ok_or("producers")?;
    let item = snapshot.require_item("gap:test:1").map_err(|f| f.detail)?;
    std::fs::write(&src, b"fn changed() {}\n").map_err(|e| e.to_string())?;
    let drift = super::super::repair_card::verify_consumed_paths(
        &dir,
        snapshot,
        item,
        &producers.consumed_sources,
        &[super::super::repair_card::native_item_path(".//src/lib.rs")],
        "repair card",
    );
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    match drift {
        Err(failure) if failure.code == CODE_STALE_SNAPSHOT => {}
        other => return Err(format!("bound-path spelling must be checked: {other:?}")),
    }
    Ok(())
}

#[test]
fn stale_snapshot_and_unknown_items_fail_closed() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let current = session
        .last_good
        .as_ref()
        .ok_or_else(|| "missing snapshot".to_string())?
        .snapshot_id
        .clone();
    match session.prepare_repair("gap:test:1", Some("snapshot:sha256:old"), None, None) {
        Ok(value) => Err(format!("stale snapshot must fail closed: {value}")),
        Err(failure) if failure.code != CODE_STALE_SNAPSHOT => {
            Err(format!("unexpected failure code: {}", failure.code))
        }
        Err(failure) => {
            if failure
                .data
                .pointer("/current_snapshot_id")
                .and_then(Value::as_str)
                != Some(current.as_str())
            {
                return Err(format!(
                    "stale prepare lost the current identity: {}",
                    failure.data
                ));
            }
            Ok(())
        }
    }?;
    match session.prepare_repair("gap:missing", None, None, None) {
        Ok(value) => Err(format!("unknown item must fail closed: {value}")),
        Err(failure) if failure.code == CODE_ITEM_NOT_FOUND => Ok(()),
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }
}

#[test]
fn attempt_identity_is_root_bound() -> Result<(), String> {
    let mut first = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let mut second = session_with(&[super::super::gaps::test_finding()?], "root:sha256:b")?;
    let one = first
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    let two = second
        .prepare_repair("gap:test:1", None, Some("root:sha256:b"), None)
        .map_err(|failure| failure.detail)?;
    let one_id = one
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing attempt id".to_string())?;
    let two_id = two
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing attempt id".to_string())?;
    if one_id == two_id {
        return Err(
            "an attempt prepared under root A must not share root B's identity".to_string(),
        );
    }
    // Root B's session cannot see root A's attempt.
    match second.repair_attempt_document(one_id, None, Some("root:sha256:b")) {
        Ok(value) => Err(format!("cross-root attempt read must fail closed: {value}")),
        Err(failure) if failure.code == CODE_ATTEMPT_NOT_FOUND => Ok(()),
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }
}

#[test]
fn superseded_attempt_fails_closed_after_refresh() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let packet = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    let attempt_id = packet
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing attempt id".to_string())?
        .to_string();
    // Changed evidence changes the evidence digest and with it the
    // snapshot identity, so a refresh supersedes the old transaction's
    // binding.
    let mut changed = super::super::gaps::test_finding()?;
    changed
        .evidence
        .push("a later analysis pass adds one more evidence line".to_string());
    let refreshed = session_with(&[changed], "root:sha256:a")?;
    session.last_good = refreshed.last_good;
    match session.repair_attempt_document(&attempt_id, None, Some("root:sha256:a")) {
        Ok(value) => Err(format!("superseded attempt must fail closed: {value}")),
        Err(failure) if failure.code == "superseded" => {
            // #11622: the failure names the item and the route to a fresh
            // transaction, for the attempt read and the receipt read alike.
            let receipt_id = super::receipt_id_for_test_wire(&attempt_id)?;
            let receipt = session
                .receipt_status_document(&receipt_id, None, Some("root:sha256:a"))
                .err()
                .ok_or("superseded receipt read must fail closed")?;
            for data in [&failure.data, &receipt.data] {
                if data["canonical_id"] != "gap:test:1"
                    || data["item_in_current_snapshot"] != true
                    || data["next"]["kind"] != "prepare_again"
                    || data["next"]["mcp"]["tool"] != "ripr_prepare_repair"
                    || data["next"]["mcp"]["arguments"]["canonical_id"] != "gap:test:1"
                {
                    return Err(format!("superseded data lost its route: {data}"));
                }
            }
            // Negative: an item that left the snapshot gets the list route.
            let mut gone = super::super::gaps::test_finding()?;
            gone.id = "finding:other".to_string();
            gone.canonical_gap = None;
            session.last_good = session_with(&[gone], "root:sha256:a")?.last_good;
            let listed = session
                .repair_attempt_document(&attempt_id, None, Some("root:sha256:a"))
                .err()
                .ok_or("must stay superseded")?;
            if listed.data["item_in_current_snapshot"] != false
                || listed.data["next"]["kind"] != "item_no_longer_listed"
            {
                return Err(format!(
                    "a vanished item must route to the list: {listed:?}"
                ));
            }
            Ok(())
        }
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }
}

/// #11622 positive twin: a refresh whose analysis evidence is unchanged
/// commits the identical snapshot identity, so the session transaction
/// stays readable (no `superseded`). This pins the premise the
/// superseded-route design rests on.
#[test]
fn unchanged_evidence_refresh_keeps_the_session_attempt_readable() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let packet = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    let attempt_id = packet
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing attempt id".to_string())?
        .to_string();
    let before = session
        .last_good
        .as_ref()
        .map(|snapshot| snapshot.snapshot_id.clone());
    let refreshed = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let after = refreshed
        .last_good
        .as_ref()
        .map(|snapshot| snapshot.snapshot_id.clone());
    if before.is_none() || before != after {
        return Err(format!(
            "identical evidence must commit the identical snapshot id: {before:?} vs {after:?}"
        ));
    }
    session.last_good = refreshed.last_good;
    session
        .repair_attempt_document(&attempt_id, None, Some("root:sha256:a"))
        .map_err(|failure| format!("unchanged refresh must not supersede: {failure:?}"))?;
    let receipt_id = super::receipt_id_for_test_wire(attempt_id)?;
    session
        .receipt_status_document(&receipt_id, None, Some("root:sha256:a"))
        .map_err(|failure| format!("unchanged refresh must keep the receipt read: {failure:?}"))?;
    Ok(())
}

#[test]
fn receipt_status_for_session_attempt_awaits_the_external_edit() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let packet = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    let attempt_id = packet
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing attempt id".to_string())?;
    let receipt_id = super::receipt_id_for_test_wire(attempt_id)?;
    let status = session
        .receipt_status_document(&receipt_id, None, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    if status.pointer("/status").and_then(Value::as_str) != Some("awaiting_edit") {
        return Err(format!("session receipt status drifted: {status}"));
    }
    if status.pointer("/receipt").is_none() {
        return Err("receipt status lost its receipt block".to_string());
    }
    if status.pointer("/attempt/state").and_then(Value::as_str) != Some("awaiting_edit") {
        return Err("receipt status lost the attempt state".to_string());
    }
    Ok(())
}

#[test]
fn unknown_and_invalid_durable_attempts_fail_closed() -> Result<(), String> {
    let root = unique_test_dir("durable-missing")?;
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    let session = WorkspaceSession::default();
    match session.repair_attempt_document(
        "repair-attempt-abcdef0123456789abcdef01",
        Some(&root),
        None,
    ) {
        Ok(value) => Err(format!("missing durable attempt must fail closed: {value}")),
        Err(failure) if failure.code == CODE_ATTEMPT_NOT_FOUND => Ok(()),
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }?;
    // A manifest that fails canonical validation reports attempt_invalid.
    let attempt_dir =
        root.join("target/ripr/repair-attempts/repair-attempt-abcdef0123456789abcdef02");
    std::fs::create_dir_all(&attempt_dir)
        .map_err(|error| format!("create attempt dir: {error}"))?;
    std::fs::write(attempt_dir.join("attempt.json"), "{not json")
        .map_err(|error| format!("write manifest: {error}"))?;
    match session.repair_attempt_document(
        "repair-attempt-abcdef0123456789abcdef02",
        Some(&root),
        None,
    ) {
        Ok(value) => Err(format!("invalid durable attempt must fail closed: {value}")),
        Err(failure) if failure.code == CODE_ATTEMPT_INVALID => Ok(()),
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }?;
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    Ok(())
}

#[test]
fn receipt_status_vocabulary_maps_the_shared_lifecycle() {
    let cases = [
        ("receipt_movement_improved", "limited"),
        ("receipt_movement_unchanged", "unchanged"),
        ("receipt_found", "limited"),
        ("receipt_stale", "stale"),
        ("receipt_gap_mismatch", "invalid"),
        ("receipt_missing", "after_pending"),
        ("receipt_not_applicable", "limited"),
        ("regressed", "regressed"),
        ("future_unknown_state", "limited"),
    ];
    for (normalized, expected) in cases {
        assert_eq!(
            receipt_status_from_lifecycle(normalized),
            expected,
            "{normalized}"
        );
    }
}

#[test]
fn terminal_receipts_preserve_stale_and_mismatch_before_completeness() {
    // Adapter controls: lifecycle specificity is independent of producer
    // completeness, while producer-invalid remains the first refusal.
    let cases = [
        ("advisory", "receipt_stale", "stale"),
        ("incomplete", "receipt_stale", "stale"),
        ("unknown", "receipt_stale", "stale"),
        ("invalid", "receipt_stale", "invalid"),
        ("advisory", "receipt_gap_mismatch", "invalid"),
        ("incomplete", "receipt_gap_mismatch", "invalid"),
        ("unknown", "receipt_gap_mismatch", "invalid"),
        ("invalid", "receipt_gap_mismatch", "invalid"),
    ];
    for (status, state, expected) in cases {
        let receipt = json!({
            "status": status,
            "provenance": { "movement": "improved" },
            "summary": { "receipt_state": state },
        });
        assert_eq!(terminal_receipt_status(&receipt), expected, "{receipt}");
    }
}

#[test]
fn terminal_legacy_regression_preserves_completeness_and_field_precedence() {
    // Literal compatibility inputs challenge the adapter, not receipt
    // authentication. The retained producer/retention fixtures below
    // separately cover the current emitted receipt form.
    let cases = [
        (
            json!({"status": "advisory", "static_movement": {"state": " \tReGrEsSeD\n"}, "summary": {"receipt_state": "receipt_found"}}),
            "regressed",
        ),
        (
            json!({"status": "advisory", "provenance": {"movement": " \tReGrEsSeD\n"}, "summary": {"receipt_state": "receipt_found"}}),
            "regressed",
        ),
        (
            json!({"status": "advisory", "static_movement": {"state": "regressed"}, "seam": {"change": "unchanged"}, "summary": {"receipt_state": "receipt_found"}}),
            "regressed",
        ),
        (
            json!({"status": "advisory", "provenance": {"movement": "unchanged"}, "static_movement": {"state": "regressed"}, "summary": {"receipt_state": "receipt_movement_unchanged"}}),
            "unchanged",
        ),
        (
            json!({"status": "incomplete", "static_movement": {"state": "regressed"}, "summary": {"receipt_state": "receipt_found"}}),
            "limited",
        ),
        (
            json!({"status": "invalid", "static_movement": {"state": "regressed"}, "summary": {"receipt_state": "receipt_found"}}),
            "invalid",
        ),
        (
            json!({"static_movement": {"state": "regressed"}, "summary": {"receipt_state": "receipt_found"}}),
            "limited",
        ),
        (
            json!({"status": "advisory", "static_movement": {"state": "improved"}, "summary": {"receipt_state": "receipt_found"}}),
            "limited",
        ),
        (
            json!({"status": "advisory", "static_movement": {"state": "regressed_extra"}, "summary": {"receipt_state": "receipt_found"}}),
            "limited",
        ),
        (
            json!({"status": "advisory", "static_movement": {"state": "regressed"}, "summary": {"receipt_state": "receipt_stale"}}),
            "stale",
        ),
        (
            json!({"status": "advisory", "static_movement": {"state": "regressed"}, "summary": {"receipt_state": "receipt_movement_improved"}}),
            "regressed",
        ),
    ];
    for (receipt, expected) in cases {
        assert_eq!(terminal_receipt_status(&receipt), expected, "{receipt}");
    }
}

#[test]
fn regressed_movement_survives_the_presence_lifecycle() -> Result<(), String> {
    // The real producer's regressed movement collapses to receipt_missing,
    // but the complete receipt still reports regression (#5155 / #5199).
    assert_receipt_case("complete_regressed")
}

const RECEIPT_FIXTURE_SEAM: &str = "seam:receipt-parity";

enum ReceiptFixtureOutcome {
    Complete,
    Incomplete(AnalysisOutcomeKind),
    Missing,
    Invalid,
}

struct ReceiptCase {
    label: &'static str,
    before: &'static str,
    after: &'static str,
    outcome: ReceiptFixtureOutcome,
    producer_status: &'static str,
    movement: &'static str,
    cli_disposition: &'static str,
    mcp_status: &'static str,
}

fn receipt_cases() -> [ReceiptCase; 8] {
    [
        ReceiptCase {
            label: "complete_improved",
            before: "weakly_gripped",
            after: "strongly_gripped",
            outcome: ReceiptFixtureOutcome::Complete,
            producer_status: "advisory",
            movement: "improved",
            cli_disposition: "finished",
            mcp_status: "improved",
        },
        ReceiptCase {
            label: "complete_changed",
            before: "activation_unknown",
            after: "propagation_unknown",
            outcome: ReceiptFixtureOutcome::Complete,
            producer_status: "advisory",
            movement: "changed",
            cli_disposition: "gap_open",
            mcp_status: "limited",
        },
        ReceiptCase {
            label: "typed_incomplete_improved",
            before: "weakly_gripped",
            after: "strongly_gripped",
            outcome: ReceiptFixtureOutcome::Incomplete(AnalysisOutcomeKind::UnsupportedInput),
            producer_status: "incomplete",
            movement: "improved",
            cli_disposition: "unconfirmed",
            mcp_status: "limited",
        },
        ReceiptCase {
            label: "partial_incomplete_improved",
            before: "weakly_gripped",
            after: "strongly_gripped",
            outcome: ReceiptFixtureOutcome::Incomplete(AnalysisOutcomeKind::PartialWithLimitations),
            producer_status: "incomplete",
            movement: "improved",
            cli_disposition: "unconfirmed",
            mcp_status: "limited",
        },
        ReceiptCase {
            label: "missing_outcome_improved",
            before: "weakly_gripped",
            after: "strongly_gripped",
            outcome: ReceiptFixtureOutcome::Missing,
            producer_status: "incomplete",
            movement: "improved",
            cli_disposition: "unconfirmed",
            mcp_status: "limited",
        },
        ReceiptCase {
            label: "invalid_outcome_improved",
            before: "weakly_gripped",
            after: "strongly_gripped",
            outcome: ReceiptFixtureOutcome::Invalid,
            producer_status: "invalid",
            movement: "improved",
            cli_disposition: "unconfirmed",
            mcp_status: "invalid",
        },
        ReceiptCase {
            label: "complete_regressed",
            before: "weakly_gripped",
            after: "ungripped",
            outcome: ReceiptFixtureOutcome::Complete,
            producer_status: "advisory",
            movement: "regressed",
            cli_disposition: "gap_open",
            mcp_status: "regressed",
        },
        ReceiptCase {
            label: "complete_unchanged",
            before: "weakly_gripped",
            after: "weakly_gripped",
            outcome: ReceiptFixtureOutcome::Complete,
            producer_status: "advisory",
            movement: "unchanged",
            cli_disposition: "gap_open",
            mcp_status: "unchanged",
        },
    ]
}

fn write_receipt_fixture(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("fixture path has no parent: {}", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("create fixture parent {}: {error}", parent.display()))?;
    std::fs::write(path, bytes)
        .map_err(|error| format!("write fixture {}: {error}", path.display()))
}

fn receipt_fixture_snapshot(root: &Path, class: &str) -> Result<String, String> {
    // Static evidence inputs, not an analyzer run. Production comparison
    // and rendering below determine movement and every receipt status.
    // The envelope is evidence-grade: terminal readers bind the verify
    // document to the retained before snapshot's validated content
    // digest, so bare seam rows no longer qualify.
    crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root,
        json!([crate::testing::verify_fixture::snapshot_seam(
            RECEIPT_FIXTURE_SEAM,
            "predicate_boundary",
            "src/lib.rs",
            1,
            class,
        )]),
    )
}

fn receipt_fixture_analysis(
    root: &Path,
    outcome: &ReceiptFixtureOutcome,
) -> Result<crate::output::agent_receipt::AgentReceiptAnalysisOutcome, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    use crate::app::analysis_outcome_artifact::{
        AnalysisOutcomeArtifactError, read_analysis_outcome_artifact_at,
    };
    use crate::output::agent_receipt::{
        AgentReceiptAnalysisOutcome, AgentReceiptUnavailableStatus,
    };

    let kind = match outcome {
        ReceiptFixtureOutcome::Complete => AnalysisOutcomeKind::CompleteNoFindings,
        ReceiptFixtureOutcome::Incomplete(kind) => *kind,
        ReceiptFixtureOutcome::Missing | ReceiptFixtureOutcome::Invalid => {
            let path = root.join("target/ripr/workflow/receipt-fixture-analysis.json");
            if matches!(outcome, ReceiptFixtureOutcome::Invalid) {
                write_receipt_fixture(&path, b"{not JSON\n")?;
            }
            let read = read_analysis_outcome_artifact_at(root, &root.display().to_string(), &path);
            return match (outcome, read) {
                (
                    ReceiptFixtureOutcome::Missing,
                    Err(error @ AnalysisOutcomeArtifactError::Missing(_)),
                ) => Ok(AgentReceiptAnalysisOutcome::Unavailable {
                    status: AgentReceiptUnavailableStatus::Missing,
                    reason: error.to_string(),
                }),
                (
                    ReceiptFixtureOutcome::Invalid,
                    Err(error @ AnalysisOutcomeArtifactError::Invalid(_)),
                ) => Ok(AgentReceiptAnalysisOutcome::Unavailable {
                    status: AgentReceiptUnavailableStatus::Invalid,
                    reason: error.to_string(),
                }),
                _ => Err("analysis fixture did not reach its intended unavailable arm".into()),
            };
        }
    };
    let limitations = if kind.is_complete() {
        Vec::new()
    } else {
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::AnalysisPipeline,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::InspectFailure,
                "inspect the fixture producer limitation",
            )?,
        )]
    };
    let typed = AnalysisOutcome::new(
        kind,
        Default::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: u64::from(kind.is_complete()),
            finding_count: 0,
        },
        limitations,
    )?;
    Ok(AgentReceiptAnalysisOutcome::Present(Box::new(typed)))
}

fn assert_retained_receipt_case(root: &Path, case: &ReceiptCase) -> Result<(), String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeginRepairAttemptOptions, TERMINAL_RECEIPT_ROLE,
        TERMINAL_VERIFY_ROLE, begin_repair_attempt_with, edit_cage_policy_from_packet,
        finish_repair_attempt, load_repair_attempt_manifest, receipt_binding_from,
        retain_terminal_evidence, write_edit_cage_baseline,
    };
    use crate::edit_cage::HeadMovement;
    use crate::output::agent_receipt::{
        AgentReceiptArtifactProvenance, AgentReceiptProvenance, AgentReceiptReading,
        render_agent_receipt_value_json,
    };
    use crate::testing::fixture_git::fixture_git_ok;

    std::fs::create_dir_all(root).map_err(|error| format!("create fixture root: {error}"))?;
    fixture_git_ok(root, &["init"])?;
    fixture_git_ok(root, &["config", "user.email", "ripr-test@example.invalid"])?;
    fixture_git_ok(root, &["config", "user.name", "RIPR Test"])?;
    write_receipt_fixture(&root.join(".gitignore"), b"/target/\n")?;
    write_receipt_fixture(&root.join("src/lib.rs"), b"pub fn value() -> u8 { 0 }\n")?;
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(root, &["commit", "--no-gpg-sign", "-m", "receipt fixture"])?;

    let workflow = root.join("target/ripr/workflow");
    let before_path = workflow.join("before.receipt-fixture.json");
    let after_path = workflow.join("after.receipt-fixture.json");
    let packet_path = workflow.join("packet.receipt-fixture.json");
    let baseline_path = workflow.join("baseline.receipt-fixture.json");
    let verify_path = workflow.join("verify.receipt-fixture.json");
    let receipt_path = root.join("target/ripr/reports/agent-receipt.json");
    let before = receipt_fixture_snapshot(root, case.before)?;
    write_receipt_fixture(&before_path, before.as_bytes())?;
    let packet = serde_json::to_string_pretty(&json!({
        "seam_id": RECEIPT_FIXTURE_SEAM,
        "allowed_edit_surface": ["tests/target.rs"],
        "forbidden_files": [],
    }))
    .map_err(|error| format!("serialize fixture packet: {error}"))?;
    write_receipt_fixture(&packet_path, packet.as_bytes())?;
    let policy = edit_cage_policy_from_packet(&packet, RECEIPT_FIXTURE_SEAM)?;
    write_edit_cage_baseline(root, &baseline_path, &policy)?;
    let prepared = begin_repair_attempt_with(BeginRepairAttemptOptions {
        root,
        root_argument: root,
        seam_id: RECEIPT_FIXTURE_SEAM,
        sources: &[
            BeforeArtifactSource {
                role: "before_snapshot",
                path: &before_path,
            },
            BeforeArtifactSource {
                role: "agent_packet",
                path: &packet_path,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &baseline_path,
            },
        ],
        expected_repository_head: None,
        next_command_suffix: None,
        store: None,
    })?;
    let retained_before_path = root.join(
        &find_manifest_artifact_by_role(&prepared.manifest, "before_snapshot")
            .ok_or_else(|| "prepared fixture omitted its before snapshot".to_string())?
            .path,
    );
    let retained_packet_path = root.join(
        &find_manifest_artifact_by_role(&prepared.manifest, "agent_packet")
            .ok_or_else(|| "prepared fixture omitted its packet".to_string())?
            .path,
    );
    write_receipt_fixture(&root.join("tests/target.rs"), b"#[test]\nfn focused() {}\n")?;
    // The after snapshot is minted at a descendant HEAD so the pair has
    // lineage: the verify document below is the canonical render the
    // retained readers recompute, and the committed focused test is the
    // ordinary descendant-commit finish.
    fixture_git_ok(root, &["add", "tests/target.rs"])?;
    fixture_git_ok(root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
    let after = receipt_fixture_snapshot(root, case.after)?;
    write_receipt_fixture(&after_path, after.as_bytes())?;
    let verify = crate::testing::verify_fixture::mint_canonical_verify(
        root,
        &retained_before_path,
        &after_path,
    )?;
    write_receipt_fixture(&verify_path, verify.as_bytes())?;
    finish_repair_attempt(
        root,
        &prepared.manifest.repair_attempt_id,
        &retained_packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let finished = load_repair_attempt_manifest(root, &prepared.manifest.repair_attempt_id)?;
    if finished.state != RepairAttemptState::ReadyToFinish {
        return Err(format!("{} fixture did not finish compliantly", case.label));
    }
    let verify_value: Value = serde_json::from_str(&verify).map_err(|error| error.to_string())?;
    let provenance = |path: &Path| -> Result<AgentReceiptArtifactProvenance, String> {
        Ok(AgentReceiptArtifactProvenance {
            path: path.display().to_string(),
            sha256: crate::agent::provenance::sha256_file(path)?,
        })
    };
    let rendered = render_agent_receipt_value_json(
        &verify_value,
        verify_path.display().to_string(),
        RECEIPT_FIXTURE_SEAM,
        Some("tests/target.rs"),
        &[],
        AgentReceiptProvenance {
            ripr_version: env!("CARGO_PKG_VERSION").to_string(),
            repo_root: root.display().to_string(),
            config_fingerprint: None,
            command_template_version: "0.1".to_string(),
            generated_at: format!(
                "unix_ms:{}",
                current_unix_ms().map_err(|failure| failure.detail)?,
            ),
            workflow_artifact: None,
            before_artifact: provenance(&retained_before_path)?,
            after_artifact: provenance(&after_path)?,
            verify_artifact: provenance(&verify_path)?,
        },
        receipt_fixture_analysis(root, &case.outcome)?,
    )?;
    let mut receipt: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    receipt["repair_attempt"] = receipt_binding_from(
        root,
        None,
        RECEIPT_FIXTURE_SEAM,
        &retained_packet_path,
        Some(finished.repair_attempt_id.as_str()),
    )
    .map_err(|error| error.message())?;
    let reading = AgentReceiptReading::from_value(&receipt);
    if reading.status.as_deref() != Some(case.producer_status)
        || reading.movement.as_deref() != Some(case.movement)
    {
        return Err(format!(
            "{} fixture producer reached unexpected status/movement: {reading:?}",
            case.label,
        ));
    }
    assert!(
        reading.test_not_run(),
        "{} fixture executed no test",
        case.label,
    );
    let mut receipt_bytes =
        serde_json::to_vec_pretty(&receipt).map_err(|error| error.to_string())?;
    receipt_bytes.push(b'\n');
    write_receipt_fixture(&receipt_path, &receipt_bytes)?;
    retain_terminal_evidence(
        root,
        &finished.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_path,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_path,
            },
        ],
    )?;
    let retained = load_repair_attempt_manifest(root, &finished.repair_attempt_id)?;
    let artifact = find_terminal_artifact_by_role(&retained, TERMINAL_RECEIPT_ROLE)
        .ok_or_else(|| "fixture retained no receipt binding".to_string())?;
    let retained_path = root.join(&artifact.path);
    let actual_bytes = std::fs::read(&retained_path)
        .map_err(|error| format!("read retained fixture receipt: {error}"))?;
    let actual_size = u64::try_from(actual_bytes.len()).map_err(|error| error.to_string())?;
    if actual_bytes != receipt_bytes
        || artifact.sha256 != crate::agent::provenance::sha256_file(&retained_path)?
        || artifact.bytes != actual_size
    {
        return Err("fixture terminal bytes did not retain their actual digest/size".into());
    }
    match load_attempt_terminal_receipt(root, &retained) {
        AttemptTerminalReceipt::Issued { value, .. } if value == receipt => {}
        other => return Err(format!("fixture did not reach authentic Issued: {other:?}")),
    }
    eprintln!(
        "receipt parity {}: attempt={} receipt={} bytes={} before={} after={} verify={}",
        case.label,
        retained.repair_attempt_id.as_str(),
        artifact.sha256,
        artifact.bytes,
        crate::agent::provenance::sha256_file(&retained_before_path)?,
        crate::agent::provenance::sha256_file(&after_path)?,
        crate::agent::provenance::sha256_file(&verify_path)?,
    );

    let cli_report = crate::app::agent_status::build_agent_status_report_from(root, root, None);
    let cli_json: Value = serde_json::from_str(
        &crate::app::agent_status::render_agent_status_json(&cli_report)?,
    )
    .map_err(|error| format!("parse CLI status fixture: {error}"))?;
    let cli_attempts = cli_json["repair_attempts"]
        .as_array()
        .ok_or_else(|| "CLI status omitted its attempt inventory".to_string())?;
    if cli_attempts.len() != 1 {
        return Err(format!(
            "fixture has {} CLI attempts, expected one",
            cli_attempts.len(),
        ));
    }
    let cli_attempt = cli_attempts
        .iter()
        .find(|attempt| attempt["attempt_id"].as_str() == Some(retained.repair_attempt_id.as_str()))
        .ok_or_else(|| "CLI status did not read this exact retained attempt".to_string())?;
    assert_eq!(
        cli_attempt["disposition"], case.cli_disposition,
        "{}",
        case.label
    );
    assert_eq!(
        cli_attempt["receipt"]["status"], case.producer_status,
        "{}",
        case.label
    );
    assert_eq!(
        cli_attempt["receipt"]["movement"], case.movement,
        "{}",
        case.label
    );
    assert_eq!(
        cli_attempt["receipt"]["shows_gap_closed"],
        case.cli_disposition == "finished",
        "{}",
        case.label,
    );

    let session = WorkspaceSession::default();
    let receipt_id = super::receipt_id_for_test_wire(retained.repair_attempt_id.as_str())?;
    let document = session
        .receipt_status_document(&receipt_id, Some(root), None)
        .map_err(|failure| format!("receipt fixture projection: {}", failure.detail))?;
    assert_eq!(document["receipt"]["status"], "issued", "{}", case.label);
    // The on-disk receipt keeps host-absolute paths; the MCP projection
    // returns neither the given nor the canonical root spelling.
    let root_text = root.display().to_string();
    let canonical_text = std::fs::canonicalize(root)
        .map_err(|error| error.to_string())?
        .display()
        .to_string();
    // Compare against serialized JSON in its escaped form: a Windows root
    // (drive letter, backslash separators) serializes with doubled
    // backslashes, so the raw spelling never occurs in the document text
    // (#16105). On Windows that made the positive control fail and both
    // leak checks vacuous.
    let json_spelling = |text: &str| -> String {
        let quoted = Value::String(text.to_string()).to_string();
        quoted
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(&quoted)
            .to_string()
    };
    let root_json = json_spelling(&root_text);
    let canonical_json = json_spelling(&canonical_text);
    assert!(
        receipt.to_string().contains(&root_json),
        "{} positive control: the on-disk receipt spells the root",
        case.label,
    );
    assert_eq!(
        document["receipt"]["document"]["provenance"]["repo_root"], ".",
        "{} embedded repo_root is projected",
        case.label,
    );
    assert!(
        !document.to_string().contains(&canonical_json),
        "{} MCP receipt status leaked the canonical root",
        case.label,
    );
    assert!(
        !document.to_string().contains(&root_json),
        "{} MCP receipt status leaked the host-local root: {document}",
        case.label,
    );
    assert!(
        document.to_string().contains("target/ripr/"),
        "{} root-relative artifact paths remain",
        case.label,
    );
    // Non-path fields survive the projection: the MCP document equals the
    // on-disk receipt after an independent naive rewrite that only
    // replaces the exact root prefix in strings and keys (`<root>/`, and
    // on Windows `<root>\` since `root.join` adds a backslash, with
    // nothing, then a remaining bare `<root>` with `.`).
    let mut fixture_roots = vec![root_text.clone(), canonical_text.clone()];
    if cfg!(windows) {
        // The repair-attempt binding records the root with `/` separators
        // (the bound-root display rule, #4287), so the naive rewrite
        // matches that spelling too (#16105).
        let forward: Vec<String> = fixture_roots
            .iter()
            .map(|spelling| spelling.replace('\\', "/"))
            .collect();
        for spelling in &forward {
            assert!(
                !document.to_string().contains(spelling.as_str()),
                "{} MCP receipt status leaked the forward-slash root {spelling}",
                case.label,
            );
        }
        fixture_roots.extend(forward);
    }
    fixture_roots.sort_by_key(|spelling| std::cmp::Reverse(spelling.len()));
    fixture_roots.dedup();
    let naive = |text: &str| -> String {
        let mut text = text.to_string();
        for spelling in &fixture_roots {
            text = text.replace(&format!("{spelling}/"), "");
            if cfg!(windows) {
                text = text.replace(&format!("{spelling}\\"), "");
            }
            text = text.replace(spelling.as_str(), ".");
        }
        text
    };
    fn naive_walk(value: &Value, naive: &dyn Fn(&str) -> String) -> Value {
        match value {
            Value::String(text) => Value::String(naive(text)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| naive_walk(item, naive)).collect())
            }
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (naive(key), naive_walk(item, naive)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    assert_eq!(
        document["receipt"]["document"],
        naive_walk(&receipt, &naive),
        "{} MCP receipt document preserves every non-root field",
        case.label,
    );
    // Discriminating spot checks on fields the root never touches.
    for pointer in [
        "/status",
        "/seam/seam_id",
        "/seam/grip_class",
        "/seam/change",
        "/seam/evidence_delta",
        "/provenance/ripr_version",
        "/provenance/movement",
        "/provenance/before_artifact/sha256",
        "/verification",
    ] {
        let on_disk = receipt
            .pointer(pointer)
            .ok_or_else(|| format!("{} fixture receipt omits {pointer}", case.label))?;
        assert_eq!(
            document["receipt"]["document"].pointer(pointer),
            Some(on_disk),
            "{} non-path field {pointer} is preserved",
            case.label,
        );
    }
    assert_eq!(
        document["receipt"]["binding"]["sha256"], artifact.sha256,
        "{}",
        case.label
    );
    assert_eq!(
        document["receipt"]["binding"]["bytes"], artifact.bytes,
        "{}",
        case.label
    );
    assert_eq!(
        terminal_receipt_status(&receipt),
        case.mcp_status,
        "{} terminal semantic reading",
        case.label,
    );
    assert_eq!(
        document["status"], case.mcp_status,
        "{} MCP/CLI parity",
        case.label
    );
    let repeated_receipt = super::receipt_id_for_test_wire(retained.repair_attempt_id.as_str())?;
    let repeated = session
        .receipt_status_document(&repeated_receipt, Some(root), None)
        .map_err(|failure| failure.detail)?;
    assert_eq!(document, repeated, "{} repeated read", case.label);

    // Intentional negative: changing retained bytes after the successful
    // comparison must revoke Issued, never reconstruct a success.
    write_receipt_fixture(&retained_path, b"tampered\n")?;
    match load_attempt_terminal_receipt(root, &retained) {
        AttemptTerminalReceipt::Unavailable { .. } => {}
        other => return Err(format!("tampered fixture remained readable: {other:?}")),
    }
    let tampered_receipt = super::receipt_id_for_test_wire(retained.repair_attempt_id.as_str())?;
    let tampered = session
        .receipt_status_document(&tampered_receipt, Some(root), None)
        .map_err(|failure| failure.detail)?;
    assert_eq!(
        tampered["status"], "invalid",
        "{} digest tamper",
        case.label
    );
    Ok(())
}

fn assert_receipt_case(label: &str) -> Result<(), String> {
    let cases = receipt_cases();
    let case = cases
        .iter()
        .find(|case| case.label == label)
        .ok_or_else(|| format!("unknown receipt fixture case: {label}"))?;
    let root = unique_test_dir(case.label)?;
    let result = assert_retained_receipt_case(&root, case);
    let cleanup = crate::testing::fixture_git::remove_fixture_tree(&root);
    result.and(cleanup)
}

#[test]
fn complete_improved_receipt_preserves_improvement() -> Result<(), String> {
    assert_receipt_case("complete_improved")
}

#[test]
fn complete_changed_receipt_never_closes_the_gap() -> Result<(), String> {
    assert_receipt_case("complete_changed")
}

#[test]
fn typed_incomplete_receipt_never_claims_improvement() -> Result<(), String> {
    assert_receipt_case("typed_incomplete_improved")
}

#[test]
fn partial_incomplete_receipt_never_claims_improvement() -> Result<(), String> {
    assert_receipt_case("partial_incomplete_improved")
}

#[test]
fn missing_outcome_receipt_never_claims_improvement() -> Result<(), String> {
    assert_receipt_case("missing_outcome_improved")
}

#[test]
fn invalid_outcome_receipt_preserves_invalid_status() -> Result<(), String> {
    assert_receipt_case("invalid_outcome_improved")
}

#[test]
fn complete_unchanged_receipt_preserves_unchanged_status() -> Result<(), String> {
    assert_receipt_case("complete_unchanged")
}

/// Begin and compliantly finish one forgery-fixture attempt, returning the
/// finished manifest. The parity cases above use the full producer path;
/// these compact fixtures mint pairs through `verify_fixture` and forge
/// them below.
fn begin_and_finish_forgery_attempt(
    root: &Path,
) -> Result<crate::app::repair_attempt::RepairAttemptManifest, String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
        edit_cage_policy_from_packet, find_manifest_artifact_by_role, finish_repair_attempt,
        load_repair_attempt_manifest, write_edit_cage_baseline,
    };
    use crate::edit_cage::HeadMovement;
    use crate::testing::fixture_git::fixture_git_ok;

    std::fs::create_dir_all(root).map_err(|error| format!("create fixture root: {error}"))?;
    fixture_git_ok(root, &["init"])?;
    fixture_git_ok(root, &["config", "user.email", "ripr-test@example.invalid"])?;
    fixture_git_ok(root, &["config", "user.name", "RIPR Test"])?;
    write_receipt_fixture(&root.join(".gitignore"), b"/target/\n")?;
    write_receipt_fixture(&root.join("src/lib.rs"), b"pub fn value() -> u8 { 0 }\n")?;
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(root, &["commit", "--no-gpg-sign", "-m", "forgery fixture"])?;
    let workflow = root.join("target/ripr/workflow");
    let before_path = workflow.join("before.forgery.json");
    let packet_path = workflow.join("packet.forgery.json");
    let baseline_path = workflow.join("baseline.forgery.json");
    write_receipt_fixture(
        &before_path,
        receipt_fixture_snapshot(root, "weakly_gripped")?.as_bytes(),
    )?;
    let packet = serde_json::to_string_pretty(&json!({
        "seam_id": RECEIPT_FIXTURE_SEAM,
        "allowed_edit_surface": ["tests/target.rs"],
        "forbidden_files": [],
    }))
    .map_err(|error| format!("serialize fixture packet: {error}"))?;
    write_receipt_fixture(&packet_path, packet.as_bytes())?;
    let policy = edit_cage_policy_from_packet(&packet, RECEIPT_FIXTURE_SEAM)?;
    write_edit_cage_baseline(root, &baseline_path, &policy)?;
    let prepared = begin_repair_attempt_with(BeginRepairAttemptOptions {
        root,
        root_argument: root,
        seam_id: RECEIPT_FIXTURE_SEAM,
        sources: &[
            BeforeArtifactSource {
                role: "before_snapshot",
                path: &before_path,
            },
            BeforeArtifactSource {
                role: "agent_packet",
                path: &packet_path,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &baseline_path,
            },
        ],
        expected_repository_head: None,
        next_command_suffix: None,
        store: None,
    })?;
    let packet_path = root.join(
        &find_manifest_artifact_by_role(&prepared.manifest, "agent_packet")
            .ok_or_else(|| "prepared fixture omitted its packet".to_string())?
            .path,
    );
    write_receipt_fixture(&root.join("tests/target.rs"), b"#[test]\nfn focused() {}\n")?;
    finish_repair_attempt(
        root,
        &prepared.manifest.repair_attempt_id,
        &packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let finished = load_repair_attempt_manifest(root, &prepared.manifest.repair_attempt_id)?;
    if finished.state != RepairAttemptState::ReadyToFinish {
        return Err("forgery fixture did not finish compliantly".to_string());
    }
    Ok(finished)
}

/// Retain a receipt/verify pair through the production path and return the
/// reloaded manifest.
fn retain_forgery_pair(
    root: &Path,
    manifest: &crate::app::repair_attempt::RepairAttemptManifest,
    receipt_bytes: &[u8],
    verify_bytes: &[u8],
) -> Result<crate::app::repair_attempt::RepairAttemptManifest, String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, TERMINAL_RECEIPT_ROLE, TERMINAL_VERIFY_ROLE,
        load_repair_attempt_manifest, retain_terminal_evidence,
    };

    let receipt_path = root.join("target/ripr/reports/agent-receipt.json");
    let verify_path = root.join("target/ripr/workflow/agent-verify.json");
    write_receipt_fixture(&receipt_path, receipt_bytes)?;
    write_receipt_fixture(&verify_path, verify_bytes)?;
    retain_terminal_evidence(
        root,
        &manifest.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_path,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_path,
            },
        ],
    )?;
    load_repair_attempt_manifest(root, &manifest.repair_attempt_id)
}

/// Rewrite one retained terminal artifact's bytes and rebind its manifest
/// entry (bytes + sha256), as a forgery that also holds the manifest
/// would. Returns the reloaded manifest.
fn rebind_forgery_artifact(
    root: &Path,
    manifest: &crate::app::repair_attempt::RepairAttemptManifest,
    role: &str,
    bytes: &[u8],
) -> Result<crate::app::repair_attempt::RepairAttemptManifest, String> {
    use crate::app::repair_attempt::{
        REPAIR_ATTEMPT_DIRECTORY, find_terminal_artifact_by_role, load_repair_attempt_manifest,
    };

    let artifact = find_terminal_artifact_by_role(manifest, role)
        .ok_or_else(|| format!("retained pair has no {role}"))?;
    write_receipt_fixture(&root.join(&artifact.path), bytes)?;
    let manifest_path = root
        .join(REPAIR_ATTEMPT_DIRECTORY)
        .join(manifest.repair_attempt_id.as_str())
        .join("attempt.json");
    let manifest_raw =
        std::fs::read_to_string(&manifest_path).map_err(|error| error.to_string())?;
    let mut manifest_value: Value =
        serde_json::from_str(&manifest_raw).map_err(|error| error.to_string())?;
    let entry = manifest_value["terminal_artifacts"]
        .as_array_mut()
        .ok_or("manifest lost terminal_artifacts")?
        .iter_mut()
        .find(|artifact| artifact["role"] == role)
        .ok_or_else(|| format!("manifest lost its {role} entry"))?;
    entry["sha256"] = Value::String(format!("sha256:{}", sha256_hex(bytes)));
    entry["bytes"] = Value::from(u64::try_from(bytes.len()).map_err(|error| error.to_string())?);
    write_receipt_fixture(
        &manifest_path,
        &serde_json::to_vec_pretty(&manifest_value).map_err(|error| error.to_string())?,
    )?;
    load_repair_attempt_manifest(root, &manifest.repair_attempt_id)
}

fn forgery_cli_disposition(root: &Path, attempt_id: &str) -> Result<String, String> {
    let report = crate::app::agent_status::build_agent_status_report_from(root, root, None);
    report
        .repair_attempts
        .iter()
        .find(|attempt| attempt.attempt_id == attempt_id)
        .map(|attempt| attempt.disposition.to_string())
        .ok_or_else(|| "CLI status lost the forged attempt".to_string())
}

fn forgery_mcp_status(root: &Path, attempt_id: &str) -> Result<String, String> {
    let receipt_id = super::receipt_id_for_test_wire(attempt_id)?;
    let document = WorkspaceSession::default()
        .receipt_status_document(&receipt_id, Some(root), None)
        .map_err(|failure| failure.detail)?;
    document["status"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "MCP receipt status is not a string".to_string())
}

/// Repair-5 MCP parity: a status-flipped retained receipt reads
/// non-improved over MCP (`invalid`) as well as CLI (`unconfirmed`).
#[test]
fn mcp_status_flip_forgery_never_claims_improvement() -> Result<(), String> {
    use crate::testing::verify_fixture::mint_bound_receipt_pair;

    let root = unique_test_dir("mcp-status-flip")?;
    let result = (|| -> Result<(), String> {
        let finished = begin_and_finish_forgery_attempt(&root)?;
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
        let retained = retain_forgery_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
        let mut forged: Value =
            serde_json::from_slice(&receipt_bytes).map_err(|error| error.to_string())?;
        forged["analysis_outcome_status"] = Value::String("incomplete".to_string());
        // Status still says advisory: the projection disagrees.
        let mut forged_bytes =
            serde_json::to_vec_pretty(&forged).map_err(|error| error.to_string())?;
        forged_bytes.push(b'\n');
        let forged_manifest = rebind_forgery_artifact(
            &root,
            &retained,
            crate::app::repair_attempt::TERMINAL_RECEIPT_ROLE,
            &forged_bytes,
        )?;
        let id = forged_manifest.repair_attempt_id.as_str();
        let cli = forgery_cli_disposition(&root, id)?;
        if cli != "unconfirmed" {
            return Err(format!(
                "status flip must read unconfirmed over CLI, got {cli}"
            ));
        }
        let mcp = forgery_mcp_status(&root, id)?;
        if mcp == "improved" {
            return Err("status flip must never claim improvement over MCP".to_string());
        }
        if mcp != "invalid" {
            return Err(format!("status flip must read invalid over MCP, got {mcp}"));
        }
        Ok(())
    })();
    let cleanup = crate::testing::fixture_git::remove_fixture_tree(&root);
    result.and(cleanup)
}

/// Repair-6/7 MCP parity: a never-promoted jointly rewritten
/// projection with present snapshots reads non-improved over MCP
/// while CLI reads it unconfirmed. Retained reads are validator-only
/// by design; admission is enforced at the promotion boundary. The
/// lineage commit below advances HEAD past the evidence head, so MCP
/// degrades the pending base to `stale`; the never-`improved` pin is
/// the security property either way.
#[test]
fn mcp_joint_forgery_with_present_snapshots_is_stale() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok;
    use crate::testing::verify_fixture::{
        mint_bound_receipt, mint_canonical_verify, mint_repo_exposure_snapshot, snapshot_seam,
    };

    let root = unique_test_dir("mcp-joint-forgery")?;
    let result = (|| -> Result<(), String> {
        let finished = begin_and_finish_forgery_attempt(&root)?;
        fixture_git_ok(&root, &["add", "tests/target.rs"])?;
        fixture_git_ok(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
        let after_path = root.join("target/ripr/workflow/after.forgery.json");
        let after = mint_repo_exposure_snapshot(
            &root,
            json!([snapshot_seam(
                RECEIPT_FIXTURE_SEAM,
                "predicate_boundary",
                "src/lib.rs",
                1,
                "weakly_gripped",
            )]),
        )?;
        write_receipt_fixture(&after_path, after.as_bytes())?;
        let retained_before = root.join(
            &find_manifest_artifact_by_role(&finished, "before_snapshot")
                .ok_or_else(|| "fixture lost retained before".to_string())?
                .path,
        );
        let verify = mint_canonical_verify(&root, &retained_before, &after_path)?;
        let verify_bytes = verify.into_bytes();
        let digest = format!("sha256:{}", sha256_hex(&verify_bytes));
        let receipt_bytes = mint_bound_receipt(&finished, "unchanged", &digest)?;
        // Joint rewrite: the verify seam change and every receipt verdict
        // field move to improved together, with the digest rebound. The
        // attempt stays unretained: the forged projection lands in the
        // compatibility files as a never-promoted pending pair.
        let mut forged_verify: Value =
            serde_json::from_slice(&verify_bytes).map_err(|error| error.to_string())?;
        let unchanged = forged_verify["unchanged_seams"]
            .as_array_mut()
            .ok_or("retained verify lost unchanged_seams")?
            .pop()
            .ok_or("retained verify lost its seam row")?;
        let mut improved_row = unchanged;
        improved_row["change"] = Value::String("improved".to_string());
        forged_verify["changed_seams"]
            .as_array_mut()
            .ok_or("retained verify lost changed_seams")?
            .push(improved_row);
        forged_verify["summary"]["unchanged"] = json!(0);
        forged_verify["summary"]["improved"] = json!(1);
        let mut forged_verify_bytes =
            serde_json::to_vec_pretty(&forged_verify).map_err(|error| error.to_string())?;
        forged_verify_bytes.push(b'\n');
        let mut forged_receipt: Value =
            serde_json::from_slice(&receipt_bytes).map_err(|error| error.to_string())?;
        forged_receipt["seam"]["change"] = Value::String("improved".to_string());
        forged_receipt["provenance"]["movement"] = Value::String("improved".to_string());
        forged_receipt["summary"]["receipt_state"] =
            Value::String("receipt_movement_improved".to_string());
        forged_receipt["summary"]["next_action"]["kind"] = Value::String("improved".to_string());
        forged_receipt["provenance"]["verify_artifact"]["sha256"] =
            Value::String(format!("sha256:{}", sha256_hex(&forged_verify_bytes)));
        let mut forged_receipt_bytes =
            serde_json::to_vec_pretty(&forged_receipt).map_err(|error| error.to_string())?;
        forged_receipt_bytes.push(b'\n');
        write_receipt_fixture(
            &root.join("target/ripr/reports/agent-receipt.json"),
            &forged_receipt_bytes,
        )?;
        write_receipt_fixture(
            &root.join("target/ripr/workflow/agent-verify.json"),
            &forged_verify_bytes,
        )?;
        let id = finished.repair_attempt_id.as_str();
        let cli = forgery_cli_disposition(&root, id)?;
        if cli != "unconfirmed" {
            return Err(format!(
                "joint forgery must read unconfirmed over CLI, got {cli}"
            ));
        }
        let mcp = forgery_mcp_status(&root, id)?;
        if mcp == "improved" {
            return Err("joint forgery must never claim improvement over MCP".to_string());
        }
        if mcp != "stale" {
            return Err(format!("joint forgery must read stale over MCP, got {mcp}"));
        }
        Ok(())
    })();
    let cleanup = crate::testing::fixture_git::remove_fixture_tree(&root);
    result.and(cleanup)
}

/// Repair-6(i) MCP parity: a never-promoted legacy projection reads
/// non-improved over MCP (`verification_pending`: no retained receipt
/// to project) while CLI reads it unconfirmed.
#[test]
fn mcp_legacy_noncanonical_pair_stays_non_improved() -> Result<(), String> {
    use crate::testing::verify_fixture::{
        mint_bound_receipt_pair, mint_repo_exposure_snapshot, snapshot_seam,
    };

    let root = unique_test_dir("mcp-legacy-noncanonical")?;
    let result = (|| -> Result<(), String> {
        let finished = begin_and_finish_forgery_attempt(&root)?;
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
        write_receipt_fixture(
            &root.join("target/ripr/reports/agent-receipt.json"),
            &receipt_bytes,
        )?;
        write_receipt_fixture(
            &root.join("target/ripr/workflow/agent-verify.json"),
            &verify_bytes,
        )?;
        let after = mint_repo_exposure_snapshot(
            &root,
            json!([snapshot_seam(
                RECEIPT_FIXTURE_SEAM,
                "predicate_boundary",
                "src/lib.rs",
                1,
                "strongly_gripped",
            )]),
        )?;
        write_receipt_fixture(
            &root.join("target/ripr/workflow/after.json"),
            after.as_bytes(),
        )?;
        let id = finished.repair_attempt_id.as_str();
        let cli = forgery_cli_disposition(&root, id)?;
        if cli != "unconfirmed" {
            return Err(format!(
                "non-canonical legacy pair must read unconfirmed over CLI, got {cli}"
            ));
        }
        let mcp = forgery_mcp_status(&root, id)?;
        if mcp == "improved" {
            return Err("legacy pair must never claim improvement over MCP".to_string());
        }
        if mcp != "verification_pending" {
            return Err(format!(
                "legacy pair must read verification_pending over MCP, got {mcp}"
            ));
        }
        Ok(())
    })();
    let cleanup = crate::testing::fixture_git::remove_fixture_tree(&root);
    result.and(cleanup)
}

#[test]
fn repair_reads_fail_closed_while_refresh_is_in_flight() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let packet = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    let attempt_id = packet
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing attempt id".to_string())?
        .to_string();
    session.in_flight = true;
    match session.repair_attempt_document(&attempt_id, None, Some("root:sha256:a")) {
        Ok(value) => Err(format!("in-flight attempt read must fail closed: {value}")),
        Err(failure) if failure.code == crate::mcp::workspace::CODE_ANALYSIS_IN_FLIGHT => Ok(()),
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }?;
    let receipt_id = super::receipt_id_for_test_wire(&attempt_id)?;
    match session.receipt_status_document(&receipt_id, None, Some("root:sha256:a")) {
        Ok(value) => Err(format!("in-flight receipt read must fail closed: {value}")),
        Err(failure) if failure.code == crate::mcp::workspace::CODE_ANALYSIS_IN_FLIGHT => Ok(()),
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }?;
    Ok(())
}

#[test]
fn evicted_transactions_keep_the_superseded_typed_code() -> Result<(), String> {
    let mut session = session_with(&[super::super::gaps::test_finding()?], "root:sha256:a")?;
    let first = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    let first_id = first
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing attempt id".to_string())?
        .to_string();
    // A refresh that changes the evidence supersedes the first binding;
    // preparing against the new snapshot evicts the old packet.
    let mut changed = super::super::gaps::test_finding()?;
    changed
        .evidence
        .push("a later analysis pass adds one more evidence line".to_string());
    let refreshed = session_with(&[changed], "root:sha256:a")?;
    session.last_good = refreshed.last_good;
    let second = session
        .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
        .map_err(|failure| failure.detail)?;
    let second_id = second
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing attempt id".to_string())?
        .to_string();
    if second_id == first_id {
        return Err("a new snapshot must bind a new attempt identity".to_string());
    }
    if session.repairs.contains_key(&first_id) {
        return Err("the superseded packet must not stay retained in memory".to_string());
    }
    match session.repair_attempt_document(&first_id, None, Some("root:sha256:a")) {
        Ok(value) => Err(format!("evicted attempt must stay superseded: {value}")),
        Err(failure) if failure.code == "superseded" => Ok(()),
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }?;
    let first_receipt = super::receipt_id_for_test_wire(&first_id)?;
    match session.receipt_status_document(&first_receipt, None, Some("root:sha256:a")) {
        Ok(value) => Err(format!("evicted receipt must stay superseded: {value}")),
        Err(failure) if failure.code == "superseded" => Ok(()),
        Err(failure) => Err(format!("unexpected failure code: {}", failure.code)),
    }?;
    // The live transaction still reads normally.
    session
        .repair_attempt_document(&second_id, None, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    Ok(())
}

#[test]
fn command_spec_modes_round_trip_without_display_authority() -> Result<(), String> {
    let direct = crate::agent::command_specs::agent_verify_command_spec(
        ".",
        "target/ripr/workflow/before.json",
        "target/ripr/workflow/after.json",
        None,
    );
    let direct_doc = command_spec_document(&direct);
    if direct_doc
        .pointer("/execution_mode")
        .and_then(Value::as_str)
        != Some("direct")
    {
        return Err(format!("direct mode drifted: {direct_doc}"));
    }
    if direct_doc.pointer("/directness").and_then(Value::as_str) != Some("direct") {
        return Err("the direct route must stay visibly direct".to_string());
    }
    let shell_required = crate::agent::command_specs::agent_regeneration_command_spec(
        crate::agent::command_specs::AgentArtifactRoute::Packet,
        ".",
        "seam-a",
        "target/out.json",
    );
    let shell_doc = command_spec_document(&shell_required);
    if shell_doc.pointer("/execution_mode").and_then(Value::as_str) != Some("shell_required")
        || shell_doc.pointer("/directness").and_then(Value::as_str) != Some("visibly_non_direct")
    {
        return Err(format!(
            "shell-required mode must stay visibly non-direct: {shell_doc}"
        ));
    }
    let manual = crate::domain::CommandSpec {
        execution_mode: crate::domain::CommandExecutionMode::Manual,
        ..shell_required.clone()
    };
    let manual_doc = command_spec_document(&manual);
    if manual_doc
        .pointer("/execution_mode")
        .and_then(Value::as_str)
        != Some("manual")
        || manual_doc.pointer("/directness").and_then(Value::as_str) != Some("visibly_non_direct")
    {
        return Err(format!(
            "manual mode must stay visibly non-direct: {manual_doc}"
        ));
    }
    for document in [&direct_doc, &shell_doc, &manual_doc] {
        for field in [
            "/command_id",
            "/role",
            "/program",
            "/args",
            "/timeout_ms",
            "/expected_exit_codes",
            "/human_display",
            "/authority_boundary",
        ] {
            if document.pointer(field).is_none() {
                return Err(format!("command spec projection lost {field}: {document}"));
            }
        }
        if document
            .pointer("/display_is_execution_authority")
            .and_then(Value::as_bool)
            != Some(false)
        {
            return Err("the display string must never carry execution authority".to_string());
        }
    }
    Ok(())
}

#[test]
fn argv_never_reconstructs_from_the_display_string() -> Result<(), String> {
    let mut spec = crate::agent::command_specs::agent_verify_command_spec(
        ".",
        "target/ripr/workflow/before.json",
        "target/ripr/workflow/after.json",
        None,
    );
    spec.args.push("pricing crate".to_string());
    let document = command_spec_document(&spec);
    let args = document
        .pointer("/args")
        .and_then(Value::as_array)
        .ok_or_else(|| "command spec lost its argv".to_string())?;
    if !args.iter().any(|arg| arg == "pricing crate") {
        return Err(format!(
            "structured argv lost the spaced argument: {document}"
        ));
    }
    let display = document
        .pointer("/human_display")
        .and_then(Value::as_str)
        .ok_or_else(|| "command spec lost its display".to_string())?;
    let naive_tokens = display.split(' ').map(str::to_string).collect::<Vec<_>>();
    let structured_args = args
        .iter()
        .map(|arg| arg.as_str().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    if naive_tokens == structured_args {
        return Err(
            "the removal experiment failed: display whitespace tokenization reproduced argv"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn resource_uri_parsing_is_strict() {
    assert_eq!(
        repair_attempt_resource_id("ripr://repair-attempt/repair-attempt-abc"),
        Some("repair-attempt-abc")
    );
    let receipt_wire = "repair-attempt-0123456789abcdef01234567";
    assert_eq!(
        receipt_resource_wire(&format!("ripr://receipt/{receipt_wire}")),
        Some(receipt_wire)
    );
    for other in [
        "ripr://workspace/status",
        "ripr://repair-attempt/",
        "ripr://repair-attempt/a/b",
        "ripr://receipt/",
        "https://example.com/receipt/x",
    ] {
        assert_eq!(repair_attempt_resource_id(other), None, "{other}");
        assert_eq!(receipt_resource_wire(other), None, "{other}");
    }
}

/// #9895: the attempt and receipt routes tolerate exactly one trailing
/// slash; a second slash or a slash leaving the id empty still misses.
#[test]
fn resource_id_routes_tolerate_one_trailing_slash() {
    for (uri, expected) in [
        (
            "ripr://repair-attempt/repair-attempt-abc/",
            Some("repair-attempt-abc"),
        ),
        ("ripr://repair-attempt/repair-attempt-abc//", None),
        ("ripr://repair-attempt//", None),
    ] {
        assert_eq!(repair_attempt_resource_id(uri), expected, "{uri}");
    }
    let receipt_wire = "repair-attempt-0123456789abcdef01234567";
    for (uri, expect_some) in [
        (format!("ripr://receipt/{receipt_wire}/"), true),
        (format!("ripr://receipt/{receipt_wire}//"), false),
        ("ripr://receipt//".to_string(), false),
    ] {
        let parsed = receipt_resource_wire(&uri);
        if expect_some {
            assert_eq!(parsed, Some(receipt_wire), "{uri}");
        } else {
            assert_eq!(parsed, None, "{uri}");
        }
    }
}

fn fix_site(inline_module: Option<&str>, new_test_kind: Option<&'static str>) -> RepairFixSite {
    RepairFixSite {
        test_name: String::new(),
        file: "src/lib.rs".to_string(),
        line: 0,
        oracle: None,
        oracle_kind: "none",
        oracle_strength: "none",
        inline_test_module: inline_module.map(str::to_string),
        new_test_kind,
    }
}

#[test]
fn prepare_limitations_distinguish_existing_test_grip_from_an_admitted_proposal() {
    let existing = prepare_limitations(&fix_site(None, None));
    assert_eq!(existing.len(), 2);
    assert!(existing[0].contains("target-admission authority has not run"));
    assert!(!existing[0].contains("new-test proposal"));
    let proposal = prepare_limitations(&fix_site(None, Some("integration")));
    assert_eq!(proposal.len(), 2);
    assert!(proposal[0].contains("new-test proposal the shared repair gate admitted"));
    assert!(!proposal[0].contains("target-admission authority has not run"));
    // Both always state that the transaction dies with the session.
    for limitations in [&existing, &proposal] {
        assert!(limitations[1].contains("the transaction is in-memory"));
        assert!(limitations[1].contains("ripr_get_repair_attempt"));
    }
}

#[test]
fn inline_test_module_boundary_confines_new_tests_to_the_governed_module() {
    assert_eq!(
        inline_test_module_boundary(&fix_site(None, None)),
        Value::Null
    );
    let boundary = inline_test_module_boundary(&fix_site(Some("tests"), Some("inline_unit")));
    assert_eq!(boundary["file"], "src/lib.rs");
    assert_eq!(boundary["module"], "tests");
    let text = boundary["boundary"].as_str().unwrap_or_default();
    assert!(
        text.contains("inside this inline test module only"),
        "{text}"
    );
    assert!(
        text.contains("production code, the module declaration and existing tests stay unchanged")
    );
    assert_eq!(boundary.as_object().map(serde_json::Map::len), Some(3));
}

#[test]
fn must_not_change_swaps_the_production_statement_for_the_inline_module_cage() {
    use crate::output::agent_seam_packets::{
        EDIT_CAGE_PRODUCTION_STATEMENT, EDIT_CAGE_TERMINALITY_WARNING,
        inline_test_module_edit_statement,
    };
    assert_eq!(
        must_not_change(&fix_site(None, None)),
        vec![
            EDIT_CAGE_PRODUCTION_STATEMENT.to_string(),
            EDIT_CAGE_TERMINALITY_WARNING.to_string()
        ]
    );
    let inline = must_not_change(&fix_site(Some("tests"), Some("inline_unit")));
    assert_eq!(
        inline,
        vec![
            inline_test_module_edit_statement("src/lib.rs", "tests"),
            EDIT_CAGE_TERMINALITY_WARNING.to_string()
        ]
    );
    assert!(inline[0].contains("src/lib.rs"));
    assert!(inline[0].contains("mod tests"));
    assert!(!inline.contains(&EDIT_CAGE_PRODUCTION_STATEMENT.to_string()));
}

/// #16979: every Rust repair target the edit cage admits is a pure insertion
/// of new test functions (inline module or external test file), so no
/// existing-test fix site may tell the agent to extend the named test; each
/// says to leave it unchanged and add a new test function, agreeing with
/// `must_not_change`.
#[test]
fn existing_fix_site_established_by_never_contradicts_the_pure_insertion_cage() {
    for (strength, inline) in [
        ("weak", Some("t")),
        ("weak", None),
        ("strong", Some("t")),
        ("strong", None),
    ] {
        let mut site = fix_site(inline, None);
        site.oracle_strength = strength;
        let text = existing_fix_site_established_by(&site);
        assert!(!text.contains("extend"), "{strength}/{inline:?}: {text}");
        assert!(
            text.contains("leave it unchanged") && text.contains("add a new test function"),
            "{strength}/{inline:?}: {text}"
        );
    }
}

/// #18296 review: the stale marker is added before the prepare bound is
/// checked and before a new transaction is committed. A ready packet that fits
/// unmarked but not with the marker returns `result_too_large` and creates no
/// transaction; the same packet on a fresh session (no failure) is served.
#[test]
fn stale_marker_at_the_response_cap_refuses_before_committing_a_transaction() -> Result<(), String>
{
    use super::super::workspace::{AttemptFailure, CODE_ANALYSIS_FAILED, CODE_RESULT_TOO_LARGE};
    let session_padded = |pad: usize| -> Result<WorkspaceSession, String> {
        let mut finding = super::super::gaps::test_finding()?;
        finding.probe.expression = format!("total >= 10000 /*{}*/", "x".repeat(pad));
        session_with(&[finding], "root:sha256:a")
    };
    let unmarked_size = |pad: usize| -> Result<usize, String> {
        let mut session = session_padded(pad)?;
        let packet = session
            .prepare_repair("gap:test:1", None, Some("root:sha256:a"), None)
            .map_err(|failure| format!("pad {pad}: {}: {}", failure.code, failure.detail))?;
        if packet["repair_packet_ready"] != json!(true) {
            return Err(format!("pad {pad}: the fixture must stay ready: {packet}"));
        }
        serde_json::to_vec(&packet)
            .map(|bytes| bytes.len())
            .map_err(|error| error.to_string())
    };
    let cap = crate::mcp::MAX_RESPONSE_BYTES;
    // Grow the packet until it sits within the marker's length of the cap.
    let base = unmarked_size(0)?;
    let per_byte = unmarked_size(1_000)?.saturating_sub(base).max(1_000) / 1_000;
    let mut pad = (cap - 60 - base) / per_byte;
    let mut size = unmarked_size(pad)?;
    while size > cap - 20 {
        pad -= 1;
        size = unmarked_size(pad)?;
    }
    while size < cap - 60 {
        pad += 1;
        size = unmarked_size(pad)?;
    }
    if size > cap {
        return Err(format!("the unmarked packet must fit: {size} > {cap}"));
    }

    let mut session = session_padded(pad)?;
    session.last_failure = Some(AttemptFailure::new(CODE_ANALYSIS_FAILED, "hiccup", "retry"));
    match session.prepare_repair("gap:test:1", None, Some("root:sha256:a"), None) {
        Err(failure) if failure.code == CODE_RESULT_TOO_LARGE => {}
        Err(failure) => return Err(format!("unexpected refusal: {failure:?}")),
        Ok(document) => {
            return Err(format!(
                "a marked packet over the cap must not be served ({} bytes)",
                serde_json::to_vec(&document).map_or(0, |bytes| bytes.len())
            ));
        }
    }
    if !session.repairs.is_empty() {
        return Err("an over-cap stale prepare must create no transaction".to_string());
    }
    Ok(())
}

#[test]
fn a_withhold_reason_names_a_few_held_files_and_counts_the_rest() {
    let files = |count: usize| {
        (0..count)
            .map(|index| format!("src/generated/file_{index}.txt"))
            .collect::<Vec<_>>()
    };
    assert_eq!(named_files(&files(1)), "src/generated/file_0.txt");
    assert!(!named_files(&files(NAMED_HELD_FILES)).contains("more"));
    let many = named_files(&files(5000));
    assert!(many.ends_with(" and 4995 more"), "{many}");
    assert!(many.contains("file_4.txt") && !many.contains("file_5.txt"));
    // The reason stays far below the response envelope whatever the tree holds.
    assert!(many.len() < 512, "{}", many.len());
}
