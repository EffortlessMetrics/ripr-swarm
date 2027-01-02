#![cfg(not(ripr_lib_test_skip = "app"))]
fn narrowed_ambiguity(
    root: &Path,
    config: &RiprConfig,
    file: &str,
    expression: &str,
    reason: String,
    seam_ids: Vec<String>,
    seam_index: &mut Option<analysis::FileSeamIndex>,
) -> StubRouteDecision {
    let line = ambiguous_line(root, config, file, expression, reason, seam_ids, seam_index);
    let plan = PendingStubRoute {
        finding_id: String::new(),
        hidden: false,
        decision: PendingStubDecision::Ambiguous(line),
    };
    finish_stub_routes(root, config, vec![plan], |file, ids| {
        classify_stub_choices(root, config, file, ids)
    })
    .pop()
    .map(|route| route.decision)
    .unwrap_or_else(|| withheld_ambiguity("missing test route"))
}

use super::*;
use crate::domain::DiscriminatorShape;
use std::collections::BTreeMap;

#[test]
fn code_lines_blank_strings_and_comments_but_keep_dereferences() {
    let uses =
        |source: &str, line: usize| names_identifier(&code_lines_of(source)[line - 1], "CAP");
    assert!(!uses("let s = \"CAP\";", 1));
    assert!(!uses("let s = \"a\\\"CAP\";", 1));
    assert!(!uses("x + 1 // CAP", 1));
    assert!(!uses("/* CAP */", 1));
    assert!(!uses("/*\n * the CAP applies\n */\nlet x = 1;", 2));
    assert!(!uses("/* a /* b */ CAP */", 1));
    assert!(!uses("let s = \"line one\nCAP two\";", 2));
    assert!(uses("x.min(CAP) // cap", 1));
    assert!(uses("let s = \"x\"; y.min(CAP)", 1));
    assert!(uses("*total += CAP;", 1));
    assert!(uses("let y = a\n    * CAP;", 2));
    assert!(uses("/* c */ CAP", 1));
    // char literals, escapes and raw strings do not desync the scan
    assert!(!uses("let q = '\"'; // CAP", 1));
    assert!(uses("let q = '\"';\nx.min(CAP)", 2));
    assert!(!uses("let q = '\\'';\nlet s = \"CAP\";", 2));
    assert!(uses("let r = r\"a\\\";\nx.min(CAP)", 2));
    assert!(!uses("let r = r#\"say \"CAP\"\"#;", 1));
    assert!(!uses("let r = br\"CAP\";", 1));
    assert!(uses("fn f<'a>(x: &'a u64) -> u64 { x.min(CAP) }", 1));
    assert_eq!(code_lines_of("a\n// b\nc").len(), 3);
}

#[test]
fn names_identifier_matches_whole_identifiers_only() {
    assert!(names_identifier("over.min(CAP) * rate", "CAP"));
    assert!(names_identifier("CAP", "CAP"));
    assert!(!names_identifier("over.min(CAPS)", "CAP"));
    assert!(!names_identifier("MAX_CAP + 1", "CAP"));
    assert!(!names_identifier("cap", "CAP"));
}

#[test]
fn names_identifier_rejects_fields_and_foreign_paths() {
    assert!(names_identifier("Self::CAP + 1", "CAP"));
    assert!(names_identifier("crate::CAP", "CAP"));
    assert!(names_identifier("super::CAP", "CAP"));
    assert!(!names_identifier("other::CAP", "CAP"));
    assert!(!names_identifier("a::b::CAP", "CAP"));
    assert!(!names_identifier("self.CAP", "CAP"));
    assert!(names_identifier("for i in 0..CAP {", "CAP"));
    assert!(names_identifier("for i in 0..=CAP {", "CAP"));
    assert!(names_identifier("&buf[..CAP]", "CAP"));
}

#[test]
fn declares_constant_sees_items_locals_and_const_generics() {
    assert!(declares_constant("pub const CAP: u64 = 5;", "CAP"));
    assert!(declares_constant("static mut CAP: u64 = 5;", "CAP"));
    assert!(declares_constant("fn f<const CAP: usize>() {}", "CAP"));
    assert!(!declares_constant("const CAPS: u64 = 5;", "CAP"));
    assert!(!declares_constant("let x = CAP;", "CAP"));
}

#[test]
fn is_test_fn_reads_the_attributes_directly_above() {
    let lines = |text: &'static str| text.lines().collect::<Vec<_>>();
    let tokio = lines("#[tokio::test]\nasync fn t() {}");
    assert!(is_test_fn(&tokio, 2));
    let stacked =
        lines("#[test]\n#[should_panic(\n    expected = \"x\"\n)]\n/// doc\n#[ignore]\nfn t() {}");
    assert!(is_test_fn(&stacked, 7));
    let doc_ends_in_brace =
        lines("#[test]\n/// takes the `{` branch;\n#[cfg(feature = \"x\")]\nfn t() {}");
    assert!(is_test_fn(&doc_ends_in_brace, 4));
    let neighbour = lines("#[test]\nfn t() {}\nfn prod() {}");
    assert!(!is_test_fn(&neighbour, 3));
    assert!(!is_test_fn(&lines("#[inline]\nfn f() {}"), 2));
}

#[test]
fn at_selector_parses_file_and_line_and_refuses_junk() {
    assert_eq!(
        TestStubSelector::parse_at("src/lib.rs:12"),
        Ok(TestStubSelector::At {
            file: "src/lib.rs".to_string(),
            line: 12,
            kind: None
        })
    );
    for junk in ["src/lib.rs", "src/lib.rs:x", ":3", "src/lib.rs:0"] {
        let error = TestStubSelector::parse_at(junk).err();
        assert!(error.is_some(), "{junk}: expected a refusal, got Ok");
        let message = error.unwrap_or_default();
        assert!(message.contains("FILE:LINE"), "{junk}: {message}");
        assert!(
            message.contains(&format!("{junk:?}")),
            "{junk}: dropped the typed value: {message}"
        );
        assert!(
            !message.contains("invalid digit"),
            "{junk}: restored std parse jargon: {message}"
        );
    }
}

#[test]
fn path_match_accepts_suffixes_in_either_direction() {
    assert!(paths_match(Path::new("crates/a/src/lib.rs"), "src/lib.rs"));
    assert!(paths_match(
        Path::new("src/lib.rs"),
        "./crates/a/src/lib.rs"
    ));
    // A backslash is a separator on Windows only (#15908).
    assert_eq!(
        paths_match(Path::new("src\\lib.rs"), "src/lib.rs"),
        !cfg!(unix)
    );
    assert!(!paths_match(Path::new("src/lib.rs"), "lib.rs.bak"));
    assert!(!paths_match(Path::new("src/mylib.rs"), "lib.rs"));
}

fn classified_at(file: &str, line: usize, class: SeamGripClass) -> ClassifiedSeam {
    use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
    use crate::analysis::test_grip_evidence::TestGripEvidence;
    use crate::domain::{Confidence, StageEvidence, StageState};
    let stage = || StageEvidence::new(StageState::Yes, Confidence::Medium, "test stage");
    let seam = RepoSeam::new(
        file,
        "owner",
        SeamKind::PredicateBoundary,
        0,
        line,
        "a >= b",
        RequiredDiscriminator::BoundaryValue {
            description: "a == b".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: stage(),
            unresolved_reach_limit: None,
            activate: stage(),
            propagate: stage(),
            observe: stage(),
            discriminate: stage(),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class,
    }
}

fn ungripped(file: &str, line: usize) -> ClassifiedSeam {
    classified_at(file, line, SeamGripClass::Ungripped)
}

fn scratch_stub_crate(label: &str, source: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-stub-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"{label}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    Ok(root)
}

/// A stub hint for one of several same-kind seams on a line names the
/// seam id (the `--at` form refuses as ambiguous); a lone seam keeps the
/// location form. The id must be the changed field's, not its sibling's.
#[cfg(feature = "lang-rust")]
#[test]
fn stub_hint_uses_the_seam_id_only_when_the_line_is_ambiguous() -> Result<(), String> {
    let source = "pub struct Config {\n    pub retries: u32,\n    pub verbose: bool,\n}\n\npub fn new() -> Config {\n    Config { retries: 5, verbose: false }\n}\n\npub fn solo() -> u32 {\n    7\n}\n";
    let root = scratch_stub_crate("hint-selector", source)?;
    let config = RiprConfig::default();
    let mut index = None;
    let seams =
        analysis::scoped_file_seams(&root, &config, &PathBuf::from("src/lib.rs"), &mut index)?;
    let field = |needle: &str| {
        seams
            .iter()
            .find(|seam| {
                seam.kind() == SeamKind::FieldConstruction && seam.expression().contains(needle)
            })
            .ok_or_else(|| format!("no field seam for {needle}"))
    };
    let retries = field("retries")?;
    let verbose = field("verbose")?;
    assert_ne!(retries.id(), verbose.id(), "precondition: two seams");
    let hint = stub_selector_args(Some(&root), retries, "field_construction");
    assert_eq!(hint, format!("--seam-id {}", retries.id().as_str()));
    assert_ne!(hint, format!("--seam-id {}", verbose.id().as_str()));
    let solo = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::ReturnValue)
        .ok_or("no return seam")?;
    let line = solo.display_line();
    assert_eq!(
        stub_selector_args(Some(&root), solo, "return_value"),
        format!("--at src/lib.rs:{line} --kind return_value")
    );
    // The selectors the hints print are runnable: each resolves through
    // the real stub resolver, and the ambiguous one targets retries.
    let resolve = |seam: &analysis::seams::RepoSeam, family: &str| {
        resolve_test_stub(&root, &config, &stub_selector(Some(&root), seam, family))
            .map_err(|error| format!("the printed selector must resolve: {error:?}"))
    };
    let by_id = resolve(retries, "field_construction")?;
    assert_eq!(by_id.seam_id, retries.id().as_str());
    let by_at = resolve(solo, "return_value")?;
    assert_eq!(by_at.seam_id, solo.id().as_str());
    // Control: the location form for the ambiguous line really refuses.
    let refused = resolve_test_stub(
        &root,
        &config,
        &TestStubSelector::At {
            file: "src/lib.rs".to_string(),
            line: retries.display_line(),
            kind: Some("field_construction".to_string()),
        },
    );
    assert!(matches!(refused, Err(TestStubError::Ambiguous { .. })));
    // Err fallback: no readable root keeps the location form.
    assert!(matches!(
        stub_selector(None, retries, "field_construction"),
        TestStubSelector::At { .. }
    ));
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

/// The MCP stub route's seam choice comes from the route `ripr check`
/// renders: a changed field on a shared construction line names the
/// changed field's validated seam id, and a lone return seam keeps the
/// location form.
#[cfg(feature = "lang-rust")]
#[test]
fn stub_route_seam_choice_names_the_changed_field_on_an_ambiguous_line() -> Result<(), String> {
    let root = scratch_stub_crate(
        "route-seam-choice",
        "pub struct Config {\n    pub retries: u32,\n    pub verbose: bool,\n}\n\npub fn new() -> Config {\n    Config { retries: 5, verbose: false }\n}\n",
    )?;
    let diff = root.join("change.patch");
    std::fs::write(
        &diff,
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7 +7 @@\n-    Config { retries: 3, verbose: false }\n+    Config { retries: 5, verbose: false }\n",
    )
    .map_err(|error| error.to_string())?;
    let output = crate::app::check_workspace(crate::app::CheckInput {
        root: root.clone(),
        diff_file: Some(diff),
        ..Default::default()
    })?;
    let config = RiprConfig::default();
    let mut index = None;
    let seams =
        analysis::scoped_file_seams(&root, &config, &PathBuf::from("src/lib.rs"), &mut index)?;
    let retries = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::FieldConstruction && seam.expression().contains("retries")
        })
        .ok_or("no retries field seam")?;
    let field = output
        .findings
        .iter()
        .find(|finding| {
            stub_route_location(finding, &root)
                .is_some_and(|(_, _, kind)| kind == "field_construction")
        })
        .ok_or("no field_construction stub-routed finding")?;
    // Precondition: the location form for this finding's line refuses.
    let (file, line, kind) = stub_route_location(field, &root).ok_or("no route")?;
    assert!(matches!(
        resolve_at_location(
            &root,
            &config,
            &file,
            line,
            Some(kind),
            &mut None,
            OldCondition::Unstated
        ),
        Err(TestStubError::Ambiguous { .. })
    ));
    assert_eq!(
        stub_route_mcp_projection(&root, field, None).0,
        StubRouteSeamChoice::SeamId(retries.id().as_str().to_string())
    );
    // Unresolved ambiguity: an expression that narrows to neither field
    // leaves both stubbable candidates, so no single id is validated and
    // the route is unrunnable rather than the refusing `--at` form.
    let mut unnarrowed = field.clone();
    unnarrowed.probe.expression = "retries: 5, verbose: false".to_string();
    assert_eq!(
        stub_route_mcp_projection(&root, &unnarrowed, None).0,
        StubRouteSeamChoice::Unrunnable
    );
    for finding in output.findings.iter().filter(|finding| {
        stub_route_location(finding, &root).is_some_and(|(_, _, kind)| kind != "field_construction")
    }) {
        let (file, line, kind) = stub_route_location(finding, &root).ok_or("no route")?;
        if resolve_at_location(
            &root,
            &config,
            &file,
            line,
            Some(kind),
            &mut None,
            OldCondition::Unstated,
        )
        .is_ok()
        {
            assert_eq!(
                stub_route_mcp_projection(&root, finding, None).0,
                StubRouteSeamChoice::Location
            );
        }
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

/// #11978: a finding line that resolves only to another line's gap gets no MCP
/// command; a line inside a multi-line condition is that condition's own, and a
/// changed constant names its consumer's line.
#[cfg(feature = "lang-rust")]
#[test]
fn stub_route_seam_choice_fails_closed_off_target() -> Result<(), String> {
    fn finding(label: &str, source: &str, diff_text: &str) -> Result<(PathBuf, Finding), String> {
        let root = scratch_stub_crate(label, source)?;
        let diff = root.join("change.patch");
        std::fs::write(&diff, diff_text).map_err(|error| error.to_string())?;
        let output = crate::app::check_workspace(crate::app::CheckInput {
            root: root.clone(),
            diff_file: Some(diff),
            ..Default::default()
        })?;
        let finding = output
            .findings
            .into_iter()
            .find(|finding| stub_route_location(finding, &root).is_some())
            .ok_or("no stub-routed finding")?;
        Ok((root, finding))
    }
    let (root, mut off_line) = finding(
        "route-off-target",
        "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    if x > 100 { 0 } else { x }\n+    if x >= 100 { 0 } else { x }\n",
    )?;
    off_line.probe.location.line = 3;
    assert_eq!(
        stub_route_mcp_projection(&root, &off_line, None).0,
        StubRouteSeamChoice::Unrunnable
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;

    let (root, mut contained) = finding(
        "route-contained",
        "pub fn both(a: u32, _b: bool) -> u32 {\n    if a\n        > 10\n    {\n        1\n    } else {\n        2\n    }\n}\n",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3 +3 @@\n-        >= 10\n+        > 10\n",
    )?;
    contained.probe.location.line = 3;
    assert_eq!(
        stub_route_mcp_projection(&root, &contained, None).0,
        StubRouteSeamChoice::Location
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;

    let (root, constant) = finding(
        "route-const",
        "pub const LIMIT: u32 = 10;\n\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub const LIMIT: u32 = 9;\n+pub const LIMIT: u32 = 10;\n",
    )?;
    let StubRouteSeamChoice::Line { line, kind } =
        stub_route_mcp_projection(&root, &constant, None).0
    else {
        return Err("a changed constant routes to its consumer's line".to_string());
    };
    assert_eq!(line, 4);
    // The consumer's kind, never the constant's own `static_unknown`, and one
    // the `--kind` flag accepts.
    TestStubSelector::parse_at(&format!("src/lib.rs:{line}"))?.with_kind(kind)?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;

    // A consumer whose stub is refused leaves no command: the location form
    // would print `--kind static_unknown`.
    let (root, refused) = finding(
        "route-const-refused",
        "pub const LIMIT: u32 = 10;\n\npub async fn over(x: u32) -> bool {\n    x > LIMIT\n}\n",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub const LIMIT: u32 = 9;\n+pub const LIMIT: u32 = 10;\n",
    )?;
    let config = RiprConfig::default();
    let route = stub_route_for_finding(&root, &config, &refused, None, &mut None);
    assert!(
        matches!(
            route.as_ref().map(|route| &route.decision),
            Some(StubRouteDecision::Refused { .. })
        ),
        "precondition, the consumer is refused: {route:?}"
    );
    assert_eq!(
        stub_route_mcp_projection(&root, &refused, None).0,
        StubRouteSeamChoice::Unrunnable
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

/// #10710: the narrowed seam is only offered when `ripr agent stub
/// --seam-id` itself produces a stub. Here the changed field's seam is
/// already strongly gripped by a whole-value assertion, so the classified
/// resolution refuses it and no stub command is printed; a gap in the
/// same shape (the test asserts one field only) does print it.
#[cfg(feature = "lang-rust")]
#[test]
fn narrowed_field_seam_is_printed_only_when_the_seam_id_stub_succeeds() -> Result<(), String> {
    const STRUCT: &str = "#[derive(Debug, PartialEq)]\npub struct P {\n    pub x: u32,\n    pub y: u32,\n}\n\npub fn mk() -> P {\n    P { x: 1, y: 3 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n";
    let gripped = format!(
        "{STRUCT}    #[test]\n    fn whole_value() {{\n        assert_eq!(mk(), P {{ x: 1, y: 3 }});\n    }}\n}}\n"
    );
    let weak = format!(
        "{STRUCT}    #[test]\n    fn one_field() {{\n        assert_eq!(mk().x, 1);\n    }}\n}}\n"
    );
    let decide = |label: &str, source: &str| -> Result<StubRouteDecision, String> {
        let root = scratch_stub_crate(label, source)?;
        let config = RiprConfig::default();
        let relative = PathBuf::from("src/lib.rs");
        let mut index = None;
        let seams = analysis::scoped_file_seams(&root, &config, &relative, &mut index)?;
        let ids = seams
            .iter()
            .filter(|seam| seam.kind() == SeamKind::FieldConstruction)
            .map(|seam| seam.id().as_str().to_string())
            .collect::<Vec<_>>();
        assert!(ids.len() >= 2, "precondition, one seam per field: {ids:?}");
        let workspace = analysis::WORKSPACE_CLASSIFIED_INVENTORIES.with(std::cell::Cell::get);
        let decision = narrowed_ambiguity(
            &root,
            &config,
            "src/lib.rs",
            "y: 3",
            "several seams".to_string(),
            ids.clone(),
            &mut index,
        );
        // A second ambiguous finding in the same file reuses the file's
        // complete classified inventory instead of rebuilding the
        // workspace index (#14369 review).
        let (again, rebuilds) = analysis::index_build_probe::observe(|| {
            narrowed_ambiguity(
                &root,
                &config,
                "src/lib.rs",
                "y: 3",
                "several seams".to_string(),
                ids.clone(),
                &mut index,
            )
        });
        assert_eq!(again, decision, "the reused decision is the same");
        assert_eq!(
            rebuilds, 0,
            "a repeated ambiguity reuses the file inventory"
        );
        // The printed `--seam-id` command, run as printed, must produce
        // the same seam's stub; it is located by the uncapped seam walk
        // (#14369). The seam-cap case runs as a subprocess in
        // `agent_stub_compiles`, since the cap is process-wide.
        let executed = match &decision {
            StubRouteDecision::SeamStub { seam_id, .. } => {
                let located = analysis::SEAM_FILE_LOCATIONS.with(std::cell::Cell::get);
                let resolved =
                    resolve_test_stub(&root, &config, &TestStubSelector::SeamId(seam_id.clone()));
                let walks = analysis::SEAM_FILE_LOCATIONS.with(std::cell::Cell::get) - located;
                Some((walks, resolved))
            }
            _ => None,
        };
        let workspace =
            analysis::WORKSPACE_CLASSIFIED_INVENTORIES.with(std::cell::Cell::get) - workspace;
        let _ = std::fs::remove_dir_all(&root);
        // #14369: candidates from one file are validated, and the seam id
        // then resolved, against that file's classified seams, never a
        // whole-workspace inventory.
        assert_eq!(
            workspace, 0,
            "a file-scoped ambiguity must not classify the whole workspace"
        );
        if let (StubRouteDecision::SeamStub { seam_id, .. }, Some((walks, resolved))) =
            (&decision, executed)
        {
            assert_eq!(walks, 1, "a seam id is located by the uncapped seam walk");
            let resolution = resolved.map_err(|error| format!("{error:?}"))?;
            assert_eq!(&resolution.seam_id, seam_id, "the printed seam resolves");
            assert!(
                resolution.outcome.is_ok() && resolution.weak_oracle_guidance.is_none(),
                "the printed seam-id command yields a stub: {:?}",
                resolution.outcome
            );
        }
        Ok(decision)
    };
    let decision = decide("narrow-weak", &weak)?;
    assert!(
        matches!(decision, StubRouteDecision::SeamStub { .. }),
        "the changed field of a weak test gets its seam-id stub: {decision:?}"
    );
    let decision = decide("narrow-gripped", &gripped)?;
    assert!(
        matches!(decision, StubRouteDecision::Refused { .. }),
        "a strongly gripped seam must not print a stub command: {decision:?}"
    );
    Ok(())
}

/// A narrowed seam that is weak-oracle (not a hard refusal) must not
/// become a plain `Refused`, which would print the hand-written step.
#[test]
fn fold_keeps_weak_oracle_distinct_from_refusal() {
    let weak = |id: &str| (id.to_string(), SeamStubOutcome::WeakOracle("fix it".into()));
    let hard = |id: &str| (id.to_string(), SeamStubOutcome::Refused("no".into()));
    let ok = |id: &str| (id.to_string(), SeamStubOutcome::Stub(StubChoice::default()));
    let why = || "several".to_string();
    assert_eq!(
        fold_seam_outcomes(vec![weak("a")], why(), true),
        StubRouteDecision::WeakOracle {
            guidance: "fix it".into()
        }
    );
    assert_eq!(
        fold_seam_outcomes(vec![weak("a"), weak("b")], why(), false),
        StubRouteDecision::WeakOracle {
            guidance: "fix it".into()
        }
    );
    assert_eq!(
        fold_seam_outcomes(vec![weak("a"), hard("b")], why(), false),
        StubRouteDecision::Refused {
            reason: "no".into()
        }
    );
    assert_eq!(
        fold_seam_outcomes(vec![hard("a")], why(), true),
        StubRouteDecision::Refused {
            reason: "no".into()
        }
    );
    // A seam missing from the inventory is not a "not a gap" claim, and a
    // withheld ambiguity never lists the resolver's unvalidated seam IDs.
    let raw = "src/lib.rs:12 holds more than one field_construction seam, so --at cannot pick one; pass one of: --seam-id a, --seam-id b";
    let withheld = fold_seam_outcomes(
        vec![("a".to_string(), SeamStubOutcome::Missing)],
        raw.to_string(),
        true,
    );
    let reason = match withheld {
        StubRouteDecision::Withheld { reason } => reason,
        other => format!("UNEXPECTED {other:?}"),
    };
    assert!(
        reason.contains("cannot pick one")
            && !reason.contains("pass one of")
            && !reason.contains("--seam-id"),
        "{reason}"
    );
    // An empty validated set can never be a choice: a Missing seam beside a
    // hard refusal is that refusal, and beside a weak oracle is the
    // strengthen-the-test guidance, never an Ambiguous with no commands.
    let missing = || ("m".to_string(), SeamStubOutcome::Missing);
    assert_eq!(
        fold_seam_outcomes(vec![missing(), hard("a")], raw.to_string(), true),
        StubRouteDecision::Refused {
            reason: "no".into()
        }
    );
    assert!(
        matches!(
            fold_seam_outcomes(vec![missing(), weak("a")], raw.to_string(), true),
            StubRouteDecision::WeakOracle { .. }
        ),
        "missing + weak oracle is weak-oracle guidance"
    );
    let choice = fold_seam_outcomes(vec![ok("a"), ok("b")], raw.to_string(), false);
    let reason = match choice {
        StubRouteDecision::Ambiguous { reason, .. } => reason,
        other => format!("UNEXPECTED {other:?}"),
    };
    assert!(
        !reason.starts_with("UNEXPECTED") && !reason.contains("pass one of"),
        "{reason}"
    );
    assert_eq!(
        fold_seam_outcomes(vec![weak("a"), ok("b")], why(), true),
        StubRouteDecision::SeamStub {
            seam_id: "b".into(),
            was: None,
        }
    );
}

/// Each withhold path of an ambiguous line returns a plain reason with
/// no unvalidated seam IDs and no command, and each is pinned separately
/// by injecting the inventory: too many candidates (the loader must not
/// run), an inventory that cannot be classified, and candidates the
/// inventory does not hold. No directory is created.
#[test]
fn narrowed_ambiguity_withholds_with_a_plain_reason() {
    let raw = "src/lib.rs:12 holds more than one field_construction seam, so --at cannot pick one; pass one of: --seam-id s0, --seam-id s1";
    let root = Path::new("no-such-root-10710");
    let config = RiprConfig::default();
    let ids = |count: usize| (0..count).map(|i| format!("s{i}")).collect::<Vec<_>>();
    type Inventory = Option<Result<Vec<ClassifiedSeam>, String>>;
    let cases: Vec<(&str, usize, Inventory)> = vec![
        ("too many", AMBIGUOUS_VALIDATION_LIMIT + 1, None),
        (
            "unclassifiable",
            2,
            Some(Err("cannot classify".to_string())),
        ),
        ("missing from inventory", 2, Some(Ok(Vec::new()))),
    ];
    for (label, count, inventory) in cases {
        let mut loaded = false;
        let plan = PendingStubRoute {
            finding_id: label.to_owned(),
            hidden: false,
            decision: PendingStubDecision::Ambiguous(AmbiguousLine {
                old: OldCondition::Unstated,
                file: Some("src/lib.rs".into()),
                candidates: ids(count),
                narrowed: false,
                reason: raw.to_owned(),
            }),
        };
        let result = finish_stub_routes(root, &config, vec![plan], |_, _| {
            loaded = true;
            inventory
                .clone()
                .unwrap_or_else(|| Err("must not load".to_string()))
        });
        let decision = result.into_iter().next().map(|r| r.decision);
        assert_eq!(loaded, label != "too many", "{label}: inventory load");
        let reason = match decision {
            Some(StubRouteDecision::Withheld { reason }) => reason,
            other => format!("UNEXPECTED {other:?}"),
        };
        assert!(
            reason.contains("cannot pick one")
                && reason.ends_with("ripr could not check which of them your change touches")
                && !reason.contains("pass one of")
                && !reason.contains("--seam-id"),
            "{label}: {reason}"
        );
    }
}

#[cfg(feature = "lang-rust")]
#[test]
fn limited_journey_hidden_unique_stub_is_not_projected() -> Result<(), String> {
    let root = scratch_stub_crate(
        "hidden-unique",
        "pub fn bulk(qty: u32) -> bool {\n    qty >= 10\n}\n",
    )?;
    let diff = root.join("change.patch");
    std::fs::write(
        &diff,
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    qty > 10\n+    qty >= 10\n",
    )
    .map_err(|error| error.to_string())?;
    let config = RiprConfig::default();
    let output = crate::app::check_workspace(crate::app::CheckInput {
        root: root.clone(),
        diff_file: Some(diff),
        ..Default::default()
    })?;
    let (selected, hidden) = crate::output::human::stub_route_subjects(&output, &config);
    assert!(selected.is_some(), "nonempty selected subject");
    let [hidden] = hidden.as_slice() else {
        return Err(format!(
            "expected one hidden stub-route subject, got {}",
            hidden.len()
        ));
    };
    // The changed boundary predicate is the selected top gap; the owner's
    // return-value sink is the one hidden unique subject this control
    // routes without a classified-inventory lookup.
    assert_eq!(hidden.probe.family.as_str(), "return_value");
    let mut index = None;
    let direct = stub_route_for_finding(&root, &config, hidden, None, &mut index)
        .ok_or("the hidden subject must independently resolve")?;
    assert!(matches!(direct.decision, StubRouteDecision::Stub { .. }));
    let original_count = INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.replace(0));
    let mut selected_index = None;
    let changed = output
        .analysis_outcome
        .as_ref()
        .and_then(|outcome| outcome.changed_lines.as_ref());
    let selected_route = stub_route_for_finding(
        &root,
        &config,
        selected.ok_or("missing selected subject")?,
        changed,
        &mut selected_index,
    )
    .ok_or("selected subject must keep its full route")?;
    let selected_inventory_calls = INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.get());
    assert!(
        selected_inventory_calls > 0,
        "positive classified-lookup control"
    );
    INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.set(0));
    let routes = check_stub_routes(&root, &config, &output, &mut index);
    assert_eq!(
        INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.get()),
        selected_inventory_calls,
        "hidden unique route must add no classified inventory lookup"
    );
    // The selected route is the full decision. Read with the diff, it also
    // names the inputs that tell the old condition from the new (#21814).
    let mut full = selected_route;
    let StubRouteDecision::Stub { preview, .. } = &mut full.decision else {
        return Err(format!("selected stub route: {full:?}"));
    };
    preview.derived_inputs = vec!["qty = 10".to_string()];
    assert!(routes.contains(&full), "{routes:?}");
    INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.set(original_count));
    assert!(routes.iter().all(|route| route.finding_id != hidden.id));
    assert!(routes.iter().any(
        |route| Some(route.finding_id.as_str()) == selected.map(|finding| finding.id.as_str())
    ));
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        "pub fn bulk(qty: u32) -> bool {\n    qty >= 10\n}\n"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn at_selector_refuses_a_suffix_that_names_two_files_with_gaps() {
    let classified = vec![
        ungripped("crates/a/src/lib.rs", 2),
        ungripped("crates/b/src/lib.rs", 2),
    ];
    let config = RiprConfig::default();
    let result = resolve_at(
        Path::new("/nonexistent"),
        &config,
        classified_candidates(&classified),
        "src/lib.rs",
        2,
        None,
        OldCondition::Unstated,
    );
    assert!(
        matches!(&result, Err(TestStubError::Ambiguous { message, .. })
            if message.contains("crates/a/src/lib.rs, crates/b/src/lib.rs")
                && message.contains("seam ID")),
        "{:?}",
        result.err()
    );
    // One full path is unambiguous and reaches the source read.
    let one = resolve_at(
        Path::new("/nonexistent"),
        &config,
        classified_candidates(&classified),
        "crates/a/src/lib.rs",
        2,
        None,
        OldCondition::Unstated,
    );
    assert!(
        matches!(&one, Err(TestStubError::Operational(_))),
        "{:?}",
        one.err()
    );
}

#[test]
fn run_command_targets_the_package_that_owns_the_stub() -> Result<(), String> {
    use crate::analysis::test_stub::TestStubPlacement;
    let root = std::env::temp_dir().join(format!(
        "ripr-stub-manifest-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("crates/a/src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/a\"]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("crates/a/Cargo.toml"),
        "[package]\nname = \"a\"\n",
    )
    .map_err(|error| error.to_string())?;
    let stub = |placement| RustTestStub {
        placement,
        test_name: "owner_boundary".to_string(),
        text: String::new(),
        already_present: false,
        fill_ins: Vec::new(),
        derived_inputs: Vec::new(),
        receiver_setup: None,
        input_setup: None,
        replaced_condition: None,
    };
    let inline = stub(TestStubPlacement::NewInlineModule {
        file: PathBuf::from("crates/a/src/lib.rs"),
        offset: 0,
    });
    let integration = stub(TestStubPlacement::NewIntegrationFile {
        file: PathBuf::from("crates/a/tests/owner.rs"),
    });
    let orphan = stub(TestStubPlacement::NewInlineModule {
        file: PathBuf::from("scripts/tool.rs"),
        offset: 0,
    });
    let inline_manifest = package_manifest_for(&root, &inline);
    let integration_manifest = package_manifest_for(&root, &integration);
    let orphan_manifest = package_manifest_for(&root, &orphan);
    let _ = std::fs::remove_dir_all(&root);

    // The workspace manifest at the root has no [package]; it is skipped.
    assert_eq!(inline_manifest, Some(PathBuf::from("crates/a/Cargo.toml")));
    assert_eq!(
        integration_manifest,
        Some(PathBuf::from("crates/a/Cargo.toml"))
    );
    assert_eq!(orphan_manifest, None);
    assert_eq!(
        run_command("crates/a/Cargo.toml", None, &inline, None).as_deref(),
        Some("cargo test --manifest-path crates/a/Cargo.toml owner_boundary")
    );
    assert_eq!(
        run_command("crates/a/Cargo.toml", None, &integration, Some("owner")).as_deref(),
        Some("cargo test --manifest-path crates/a/Cargo.toml --test owner owner_boundary")
    );
    assert_eq!(
        run_command("crates/a/Cargo.toml", None, &integration, None),
        None
    );
    assert_eq!(
        run_command("Cargo.toml", Some("pricing"), &integration, Some("owner")).as_deref(),
        Some("cargo test --manifest-path Cargo.toml -p pricing --test owner owner_boundary")
    );
    // A `[[test]]` name may hold a space or a sign that a shell reads.
    for name in ["owner cases", "owner&cases"] {
        let quoted = crate::agent::loop_commands::shell_arg(name);
        assert_ne!(quoted, name);
        assert_eq!(
            run_command("Cargo.toml", None, &integration, Some(name)),
            Some(format!(
                "cargo test --manifest-path Cargo.toml --test {quoted} owner_boundary"
            ))
        );
    }
    Ok(())
}

#[test]
fn focused_test_run_command_names_the_target_or_refuses() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-focused-run-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"price\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    // Inline module files (declared or not) and bench files get no
    // command: only an established integration target is exact.
    std::fs::create_dir_all(root.join("src/tests")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("benches")).map_err(|error| error.to_string())?;
    for (path, text) in [
        ("src/lib.rs", "pub fn f() {}\n#[cfg(test)]\nmod tests;\n"),
        ("src/tests/mod.rs", "mod pricing;\n"),
        ("src/tests/pricing.rs", "#[test]\nfn equal_threshold() {}\n"),
        ("src/stray.rs", "#[test]\nfn t() {}\n"),
        ("tests/pricing.rs", "#[test]\nfn equal_threshold() {}\n"),
        ("benches/pricing.rs", "#[test]\nfn t() {}\n"),
    ] {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())?;
    }
    let manifest = shell_arg(&root_path_display(&root.join("Cargo.toml")));
    assert_eq!(focused_test_run_command(&root, "src/stray.rs", "t"), None);
    assert_eq!(
        focused_test_run_command(&root, "tests/pricing.rs", "equal_threshold"),
        Some(format!(
            "cargo test --manifest-path {manifest} --test pricing equal_threshold"
        ))
    );
    // A `./` spelling names the same target.
    assert_eq!(
        focused_test_run_command(&root, "./tests/pricing.rs", "equal_threshold"),
        Some(format!(
            "cargo test --manifest-path {manifest} --test pricing equal_threshold"
        ))
    );
    assert_eq!(
        focused_test_run_command(&root, "src/lib.rs", "equal_threshold"),
        None
    );
    // No exact command: a non-identifier name, a non-Rust file, or a
    // file outside any package.
    assert_eq!(
        focused_test_run_command(&root, "tests/pricing.rs", "a b; rm"),
        None
    );
    assert_eq!(
        focused_test_run_command(&root, "tests/test_pricing.py", "test_x"),
        None
    );
    let orphan = root.join("orphan");
    std::fs::create_dir_all(orphan.join("tests")).map_err(|error| error.to_string())?;
    assert_eq!(
        focused_test_run_command(&orphan, "tests/pricing.rs", "t"),
        None
    );
    // A `tests` directory under `src/` is an inline module file of the
    // library, not an integration target (#14320 review), so it gets no
    // `--test` command either.
    assert_eq!(
        focused_test_run_command(&root, "src/tests/pricing.rs", "equal_threshold"),
        None
    );
    assert_eq!(
        focused_test_run_command(&root, "benches/pricing.rs", "t"),
        None
    );
    // A manifest target name with shell syntax is never printed.
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"price\"\nedition = \"2021\"\n\n[[test]]\nname = \"p;touch x\"\npath = \"tests/pricing.rs\"\n",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(
        focused_test_run_command(&root, "tests/pricing.rs", "t"),
        None
    );
    // `autotests = false` without an entry leaves the target unnamed.
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"price\"\nedition = \"2021\"\nautotests = false\n",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(
        focused_test_run_command(&root, "tests/pricing.rs", "t"),
        None
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #16186: a proposal's focused-result command runs the proposed file's
/// own target through its member manifest, even when that member is not a
/// workspace default member and the file is not written yet; an inline
/// file keeps the generic guidance.
#[test]
fn focused_result_run_command_names_the_member_target() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-focused-result-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    for dir in ["alpha/src", "beta/src", "beta/tests"] {
        std::fs::create_dir_all(root.join(dir)).map_err(|error| error.to_string())?;
    }
    for (path, text) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"alpha\", \"beta\"]\ndefault-members = [\"alpha\"]\nresolver = \"3\"\n",
        ),
        (
            "alpha/Cargo.toml",
            "[package]\nname = \"alpha\"\nedition = \"2024\"\n",
        ),
        ("alpha/src/lib.rs", ""),
        (
            "beta/Cargo.toml",
            "[package]\nname = \"beta\"\nedition = \"2024\"\n",
        ),
        ("beta/src/lib.rs", "pub fn f() {}\n"),
        ("beta/tests/smoke.rs", "#[test]\nfn smoke() {}\n"),
    ] {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())?;
    }
    let manifest = shell_arg(&root_path_display(&root.join("beta/Cargo.toml")));
    assert_eq!(
        focused_result_run_command(&root, "beta/tests/pricing.rs"),
        Some(format!(
            "cargo +nightly test --manifest-path {manifest} -p beta --test pricing -- -Z unstable-options --format json"
        ))
    );
    assert_eq!(focused_result_run_command(&root, "beta/src/lib.rs"), None);
    assert_eq!(
        focused_result_run_command(&root, "beta/tests/pricing.py"),
        None
    );
    // An existing directory target of the same name: creating the flat
    // file would make `--test pricing` ambiguous, so nothing is printed.
    std::fs::create_dir_all(root.join("beta/tests/pricing")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("beta/tests/pricing/main.rs"), "")
        .map_err(|error| error.to_string())?;
    assert_eq!(
        focused_result_run_command(&root, "beta/tests/pricing.rs"),
        None
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn focused_test_run_command_keeps_a_literal_backslash_unix_root() -> Result<(), String> {
    // A literal `\` is part of a Unix directory name and must survive
    // into the printed manifest path (#14320 review).
    let root = std::env::temp_dir()
        .join(format!(
            "ripr-focused-root-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos()
        ))
        .join(if cfg!(unix) { "team\\repo" } else { "repo" });
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"price\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        "#[test]\nfn equal_threshold() {}\n",
    )
    .map_err(|error| error.to_string())?;
    let command = focused_test_run_command(&root, "tests/pricing.rs", "equal_threshold")
        .ok_or("an established integration target must get a command")?;
    assert!(
        command.ends_with(" --test pricing equal_threshold"),
        "{command}"
    );
    if cfg!(unix) {
        assert!(command.contains("team\\repo"), "{command}");
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn integration_target_name_follows_cargo_target_registration() -> Result<(), String> {
    use crate::analysis::test_stub::TestStubPlacement;
    let root = std::env::temp_dir().join(format!(
        "ripr-stub-target-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("pkg")).map_err(|error| error.to_string())?;
    let stub = |file: &str| RustTestStub {
        placement: TestStubPlacement::ExistingIntegrationFile {
            file: PathBuf::from(file),
        },
        test_name: "t".to_string(),
        text: String::new(),
        already_present: false,
        fill_ins: Vec::new(),
        derived_inputs: Vec::new(),
        receiver_setup: None,
        input_setup: None,
        replaced_condition: None,
    };
    let got = |tail: &str, file: &str| -> Result<Option<String>, String> {
        std::fs::write(
            root.join("pkg/Cargo.toml"),
            format!(
                "[package]\nname = \"pkg\"\n{}{tail}",
                if tail.contains("edition") || tail.starts_with("[[test]]\nname = \"other\"") {
                    ""
                } else {
                    "edition = \"2021\"\n"
                }
            ),
        )
        .map_err(|error| error.to_string())?;
        Ok(integration_target_name(
            &root,
            Path::new("pkg/Cargo.toml"),
            &stub(file),
        ))
    };
    let some = |name: &str| Some(name.to_string());
    let result = (|| {
        // auto-discovered: file stem, or the directory of `main.rs`
        assert_eq!(got("", "pkg/tests/discount.rs")?, some("discount"));
        assert_eq!(got("", "pkg/tests/grp/main.rs")?, some("grp"));
        assert_eq!(got("", "pkg/tests/grp/helper.rs")?, None);
        assert_eq!(got("", "pkg/src/lib.rs")?, None);
        // an explicit entry renames the target: its name, not the stem
        let renamed = "[[test]]\nname = \"pricing\"\npath = \"tests/discount.rs\"\n";
        assert_eq!(got(renamed, "pkg/tests/discount.rs")?, some("pricing"));
        // path spelling is normalized
        let dotted = "[[test]]\nname = \"pricing\"\npath = \"./tests/discount.rs\"\n";
        assert_eq!(got(dotted, "pkg/tests/discount.rs")?, some("pricing"));
        // an entry without `path` defaults to tests/<name>.rs
        let default_path = "[[test]]\nname = \"discount\"\n";
        assert_eq!(
            got(default_path, "pkg/tests/discount.rs")?,
            some("discount")
        );
        // a sibling file keeps its own stem when another file is renamed
        assert_eq!(got(renamed, "pkg/tests/other.rs")?, some("other"));
        // `autotests = false`: only an explicit entry registers a target
        let off = "autotests = false\n";
        assert_eq!(got(off, "pkg/tests/discount.rs")?, None);
        let off_explicit = format!("{off}{renamed}");
        assert_eq!(
            got(&off_explicit, "pkg/tests/discount.rs")?,
            some("pricing")
        );
        // an explicit entry stealing the inferred name leaves the file unreachable
        let stolen = "[[test]]\nname = \"discount\"\npath = \"tests/elsewhere.rs\"\n";
        assert_eq!(got(stolen, "pkg/tests/discount.rs")?, None);
        // a target that needs features is not runnable by a bare command
        let gated = format!("{renamed}required-features = [\"extra\"]\n");
        assert_eq!(got(&gated, "pkg/tests/discount.rs")?, None);
        // `harness = false` is not run by a plain test command
        let no_harness = format!("{renamed}harness = false\n");
        assert_eq!(got(&no_harness, "pkg/tests/discount.rs")?, None);
        // a pathless entry may live at tests/<name>/main.rs
        let dir_default = "[[test]]\nname = \"grp\"\n";
        assert_eq!(got(dir_default, "pkg/tests/grp/main.rs")?, some("grp"));
        assert_eq!(got(dir_default, "pkg/tests/grp.rs")?, some("grp"));
        // edition 2015: an explicit entry disables legacy auto-discovery
        let other = "[[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
        let e2015 = format!("edition = \"2015\"\n{other}");
        assert_eq!(got(&e2015, "pkg/tests/discount.rs")?, None);
        assert_eq!(got(other, "pkg/tests/discount.rs")?, None);
        // ...unless autotests = true is explicit
        let e2015_on = format!("edition = \"2015\"\nautotests = true\n{other}");
        assert_eq!(got(&e2015_on, "pkg/tests/discount.rs")?, some("discount"));
        // 2015 with no explicit entry still auto-discovers
        let bare = got("edition = \"2015\"\n", "pkg/tests/discount.rs")?;
        assert_eq!(bare, some("discount"));
        // 2018+ with an explicit entry still auto-discovers
        let e2018 = format!("edition = \"2018\"\n{other}");
        assert_eq!(got(&e2018, "pkg/tests/discount.rs")?, some("discount"));
        // inherited edition comes from the workspace root
        let inherit = format!("edition.workspace = true\n{other}");
        let ws = |edition: &str| {
            std::fs::write(
                root.join("Cargo.toml"),
                format!("[workspace]\nmembers = [\"pkg\"]\n[workspace.package]\nedition = \"{edition}\"\n"),
            )
            .map_err(|error| error.to_string())
        };
        ws("2021")?;
        assert_eq!(got(&inherit, "pkg/tests/discount.rs")?, some("discount"));
        ws("2015")?;
        assert_eq!(got(&inherit, "pkg/tests/discount.rs")?, None);
        // unresolvable inheritance fails closed
        std::fs::remove_file(root.join("Cargo.toml")).map_err(|error| error.to_string())?;
        assert_eq!(got(&inherit, "pkg/tests/discount.rs")?, None);
        // an unusable `path` matches nothing: never fall back to the name
        for bad in ["../shared/d.rs", "/abs/d.rs"] {
            let entry = format!("[[test]]\nname = \"discount\"\npath = \"{bad}\"\n");
            assert_eq!(got(&entry, "pkg/tests/discount.rs")?, None);
        }
        // an unparseable edition only matters when explicit entries exist
        let future = "edition = \"future\"\n";
        assert_eq!(got(future, "pkg/tests/discount.rs")?, some("discount"));
        assert_eq!(
            got(&format!("{future}{other}"), "pkg/tests/discount.rs")?,
            None
        );
        // autotests = false decides without needing the edition
        let off_inherit = format!("edition.workspace = true\nautotests = false\n{other}");
        assert_eq!(got(&off_inherit, "pkg/tests/discount.rs")?, None);
        // a root package inheriting from its own manifest's [workspace.package]
        std::fs::write(
            root.join("Cargo.toml"),
            format!(
                "[package]\nname = \"rootpkg\"\nedition.workspace = true\n{other}[workspace]\n[workspace.package]\nedition = \"2021\"\n"
            ),
        )
        .map_err(|error| error.to_string())?;
        let root_stub = stub("tests/discount.rs");
        assert_eq!(
            integration_target_name(&root, Path::new("Cargo.toml"), &root_stub),
            some("discount")
        );
        // both tests/<n>.rs and tests/<n>/main.rs: cargo reports a duplicate
        std::fs::create_dir_all(root.join("pkg/tests/grp")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("pkg/tests/grp/main.rs"), "")
            .map_err(|error| error.to_string())?;
        std::fs::write(root.join("pkg/tests/grp.rs"), "").map_err(|error| error.to_string())?;
        assert_eq!(got("", "pkg/tests/grp/main.rs")?, None);
        assert_eq!(got("", "pkg/tests/grp.rs")?, None);
        // in-package `..` resolves lexically; an escaping one matches nothing
        let dotdot = "[[test]]\nname = \"pricing\"\npath = \"tests/../tests/discount.rs\"\n";
        assert_eq!(got(dotdot, "pkg/tests/discount.rs")?, some("pricing"));
        let escape = "[[test]]\nname = \"discount\"\npath = \"../x/../tests/discount.rs\"\n";
        assert_eq!(got(escape, "pkg/tests/discount.rs")?, None);
        // a name-only entry is ambiguous when both layouts exist
        std::fs::create_dir_all(root.join("pkg/tests/amb")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("pkg/tests/amb.rs"), "").map_err(|error| error.to_string())?;
        std::fs::write(root.join("pkg/tests/amb/main.rs"), "")
            .map_err(|error| error.to_string())?;
        let amb = "[[test]]\nname = \"amb\"\n";
        assert_eq!(got(amb, "pkg/tests/amb.rs")?, None);
        assert_eq!(got(amb, "pkg/tests/amb/main.rs")?, None);
        // positive vs unresolved lookups
        std::fs::write(
            root.join("pkg/Cargo.toml"),
            "[package]\nname = \"pkg\"\nautotests = false\n",
        )
        .map_err(|error| error.to_string())?;
        let lookup =
            |file: &str| integration_target_lookup(&root, Path::new("pkg/Cargo.toml"), &stub(file));
        assert_eq!(lookup("pkg/tests/discount.rs"), TargetLookup::NotRegistered);
        // registered but not runnable by a bare command: unresolved
        for tail in ["harness = false\n", "required-features = [\"extra\"]\n"] {
            std::fs::write(
                root.join("pkg/Cargo.toml"),
                format!(
                    "[package]\nname = \"pkg\"\n[[test]]\nname = \"pricing\"\npath = \"tests/discount.rs\"\n{tail}"
                ),
            )
            .map_err(|error| error.to_string())?;
            assert_eq!(lookup("pkg/tests/discount.rs"), TargetLookup::Unresolved);
        }
        std::fs::write(
            root.join("pkg/Cargo.toml"),
            "[package]\nname = \"pkg\"\nedition = \"future\"\n[[test]]\nname = \"o\"\npath = \"tests/o.rs\"\n",
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(lookup("pkg/tests/discount.rs"), TargetLookup::Unresolved);
        // only the nearest workspace counts: an inner `[workspace]` without
        // an edition does not fall through to an outer one
        let write = |path: &str, text: &str| -> Result<(), String> {
            if let Some(parent) = Path::new(path).parent() {
                std::fs::create_dir_all(root.join(parent)).map_err(|error| error.to_string())?;
            }
            std::fs::write(root.join(path), text).map_err(|error| error.to_string())
        };
        write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"pkg\"]\n[workspace.package]\nedition = \"2021\"\n",
        )?;
        assert_eq!(got(&inherit, "pkg/tests/discount.rs")?, some("discount"));
        write("pkg/Cargo.toml", "[workspace]\n")?;
        let inner = format!("[package]\nname = \"in\"\nedition.workspace = true\n{other}");
        write("pkg/in/Cargo.toml", &inner)?;
        let nested = integration_target_lookup(
            &root,
            Path::new("pkg/in/Cargo.toml"),
            &stub("pkg/in/tests/discount.rs"),
        );
        assert_eq!(nested, TargetLookup::Unresolved);
        // an explicit `package.workspace` pointer selects the outer workspace
        let pointed = format!(
            "[package]\nname = \"in\"\nworkspace = \"../..\"\nedition.workspace = true\n{other}"
        );
        write("pkg/in/Cargo.toml", &pointed)?;
        let by_pointer = integration_target_lookup(
            &root,
            Path::new("pkg/in/Cargo.toml"),
            &stub("pkg/in/tests/discount.rs"),
        );
        assert_eq!(by_pointer, TargetLookup::Name("discount".to_string()));
        Ok::<(), String>(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn kind_selects_a_probe_family_and_applies_to_at_only() {
    let at = TestStubSelector::parse_at("src/lib.rs:2").and_then(|at| at.with_kind("error_path"));
    assert_eq!(
        at,
        Ok(TestStubSelector::At {
            file: "src/lib.rs".to_string(),
            line: 2,
            kind: Some("error_path".to_string()),
        })
    );
    assert!(matches!(
        TestStubSelector::parse_at("src/lib.rs:2")
            .and_then(|at| at.with_kind("static_unknown")),
        Err(message) if message.contains("--kind expects a probe family")
    ));
    assert!(matches!(
        TestStubSelector::SeamId("abc".to_string()).with_kind("predicate"),
        Err(message) if message.contains("--at only")
    ));
}

/// #5471: a finding line can hold seams of several kinds. The finding's
/// probe family picks the one `check` reported; without it the seam on
/// the line wins.
#[test]
fn kind_ranks_the_matching_seam_ahead_of_a_nearer_one() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-stub-kind-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"kind\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn check(input: &str) -> Result<u8, E> {\n    if input.is_empty() {\n        return Err(E::Long);\n    }\n    Ok(1)\n}\n\n#[derive(Debug, PartialEq)]\npub enum E {\n    Long,\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let config = RiprConfig::default();
    let kind_of = |kind: Option<&str>| -> Result<(String, bool), String> {
        let resolution = resolve_at_location(
            &root,
            &config,
            "src/lib.rs",
            2,
            kind,
            &mut None,
            OldCondition::Unstated,
        )
        .map_err(|error| format!("{error:?}"))?;
        let seams =
            analysis::scoped_file_seams(&root, &config, Path::new("src/lib.rs"), &mut None)?;
        let seam = seams
            .iter()
            .find(|seam| seam.id().as_str() == resolution.seam_id)
            .ok_or("resolved seam is in the file")?;
        Ok((seam.kind().as_str().to_string(), resolution.outcome.is_ok()))
    };
    let plain = kind_of(None);
    let error_path = kind_of(Some("error_path"));
    let predicate = kind_of(Some("predicate"));
    let _ = std::fs::remove_dir_all(&root);
    let boundary = SeamKind::PredicateBoundary.as_str().to_string();
    let variant = SeamKind::ErrorVariant.as_str().to_string();
    assert_eq!(plain?, (boundary.clone(), true));
    assert_eq!(error_path?, (variant, true));
    assert_eq!(predicate?, (boundary, true));
    Ok(())
}

/// #18472: `--at` names the changed line, but a seam's `display_line` is
/// where its expression starts. A predicate written across two lines starts
/// on the first one, so the seam whose span contains the named line is the
/// one the finding means; a seam that merely starts there is not.
#[test]
fn at_prefers_the_seam_whose_span_contains_the_named_line() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-stub-span-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"span\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    // `self.limit >= amount` starts on line 7 and continues on line 8, where
    // the one-line predicate `amount > 0` also lives. `positive` holds a
    // one-line predicate of its own on line 16.
    std::fs::write(
        root.join("src/lib.rs"),
        "pub struct Limit {\n    limit: u32,\n}\n\nimpl Limit {\n    pub fn allows(&self, amount: u32) -> bool {\n        if self.limit\n            >= amount && amount > 0 {\n            true\n        } else {\n            false\n        }\n    }\n\n    pub fn positive(amount: u32) -> bool {\n        amount > 0\n    }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let config = RiprConfig::default();
    let resolved_line = |line: usize, kind: Option<&str>| -> Result<(bool, usize), String> {
        let resolution = resolve_at_location(
            &root,
            &config,
            "src/lib.rs",
            line,
            kind,
            &mut None,
            OldCondition::Unstated,
        )
        .map_err(|error| format!("{error:?}"))?;
        if resolution.outcome.is_err() {
            return Ok((false, 0));
        }
        let seams =
            analysis::scoped_file_seams(&root, &config, Path::new("src/lib.rs"), &mut None)?;
        let seam = seams
            .iter()
            .find(|seam| seam.id().as_str() == resolution.seam_id)
            .ok_or("resolved seam is in the file")?;
        Ok((true, seam.display_line()))
    };
    // The two-line predicate: line 8 is inside the span of the seam that
    // starts on line 7, so `--at 8 --kind predicate` routes there.
    let (resolved, start) = resolved_line(8, Some("predicate"))?;
    assert!(resolved, "the two-line predicate resolves to a seam");
    assert_eq!(
        start, 7,
        "the seam whose span contains line 8 is the one that starts on line 7"
    );
    // The control: a one-line predicate still routes to its own line.
    let (resolved, start) = resolved_line(16, Some("predicate"))?;
    assert!(resolved, "the one-line predicate resolves to a seam");
    assert_eq!(
        start, 16,
        "a one-line predicate still routes to its own line"
    );
    Ok(())
}

#[test]
fn scoped_file_names_only_a_file_under_the_root() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-stub-scoped-file-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("crates/a/src")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("crates/a/src/lib.rs"), "").map_err(|error| error.to_string())?;
    let exact = scoped_file(&root, "crates/a/src/lib.rs");
    let dotted = scoped_file(&root, "./crates/a/src/lib.rs");
    let windows = scoped_file(&root, "crates\\a\\src\\lib.rs");
    let absolute = scoped_file(&root, &root.join("crates/a/src/lib.rs").to_string_lossy());
    // A suffix is not a file under the root: it keeps the repo-wide
    // lookup and its more-than-one-file refusal.
    let suffix = scoped_file(&root, "src/lib.rs");
    let directory = scoped_file(&root, "crates/a/src");
    // A path that leaves the root, by `..` or a symlink, is not under it.
    let outside = root.with_extension("outside.rs");
    std::fs::write(&outside, "").map_err(|error| error.to_string())?;
    let outside_name = outside
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let dotdot = scoped_file(&root, &format!("crates/../../{outside_name}"));
    #[cfg(unix)]
    let linked = {
        std::os::unix::fs::symlink(&outside, root.join("crates/a/src/link.rs"))
            .map_err(|error| error.to_string())?;
        scoped_file(&root, "crates/a/src/link.rs")
    };
    let _ = std::fs::remove_file(&outside);
    let _ = std::fs::remove_dir_all(&root);
    let expected = Some(PathBuf::from("crates/a/src/lib.rs"));
    assert_eq!(exact, expected);
    assert_eq!(dotted, expected);
    assert_eq!(windows, expected);
    assert_eq!(absolute, expected);
    assert_eq!(suffix, None);
    assert_eq!(directory, None);
    assert_eq!(dotdot, None);
    #[cfg(unix)]
    assert_eq!(linked, None);
    Ok(())
}

#[test]
fn line_of_offset_is_one_based() {
    assert_eq!(line_of_offset("a\nb\nc", 0), 1);
    assert_eq!(line_of_offset("a\nb\nc", 2), 2);
    assert_eq!(line_of_offset("a\nb\nc", 4), 3);
}

#[test]
fn classified_candidates_omit_strongly_gripped_seams() {
    let classified = vec![
        ungripped("src/lib.rs", 2),
        classified_at("src/lib.rs", 4, SeamGripClass::StronglyGripped),
    ];
    let candidates = classified_candidates(&classified);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].seam().display_line(), 2);
}

/// #13884: the `--at` disclosure lookup (also run by `ripr check`'s stub
/// route) evaluates only the selected seam, not every seam in its file,
/// and returns that seam's whole-file class.
#[test]
fn inventory_entry_facts_evaluates_only_the_selected_seam() -> Result<(), String> {
    let source = (0..6)
        .map(|n| format!("pub fn over_{n}(value: i32) -> bool {{\n    value > {n}\n}}\n"))
        .collect::<String>();
    let config = RiprConfig::default();
    let root = scratch_stub_crate("one-seam-facts", &source)?;
    analysis::evaluation_probe::reset();
    let full = analysis::inventory_diff_scoped_classified_seams_at_with_config(
        &root,
        &config,
        &[PathBuf::from("src/lib.rs")],
        &[],
    )?;
    // The whole-file inventory the lookup used before evaluates every seam.
    assert_eq!(
        analysis::evaluation_probe::evaluated(),
        full.classified.len()
    );
    assert!(
        full.classified.len() >= 6,
        "fixture must hold a seam per function"
    );
    let target = full
        .classified
        .get(3)
        .ok_or("fixture must hold a fourth seam")?;
    let target_id = target.seam.id().as_str().to_string();

    analysis::evaluation_probe::reset();
    let facts = inventory_entry_facts(&root, &config, "src/lib.rs", &target_id);
    let evaluated = analysis::evaluation_probe::evaluated();
    // An unchanged repeat lookup of the same seam reuses that result.
    analysis::evaluation_probe::reset();
    let repeat = inventory_entry_facts(&root, &config, "src/lib.rs", &target_id);
    let repeat_evaluated = analysis::evaluation_probe::evaluated();
    let _ = std::fs::remove_dir_all(&root);

    assert_eq!(evaluated, 1);
    assert_eq!(repeat_evaluated, 0);
    let entry = facts.ok_or("selected seam must be found")?;
    let repeat_entry = repeat.ok_or("repeat lookup must find the selected seam")?;
    // The lookup now returns the retained classified entry (#13383).
    assert_eq!(repeat_entry.seam.id().as_str(), entry.seam.id().as_str());
    assert_eq!(repeat_entry.class, entry.class);
    assert_eq!(entry.seam.id().as_str(), target_id);
    assert_eq!(entry.class, target.class);
    assert_eq!(
        super::super::task_first::weak_oracle_guidance(&entry, None, None),
        super::super::task_first::weak_oracle_guidance(target, None, None)
    );
    Ok(())
}

/// #13340: a failed evidence warm leaves opaque stand-in seams, so the
/// scoped `--at` stub refuses (and the disclosure lookup stays empty)
/// instead of scaffolding from them. The unarmed control uses a separate
/// root so a cached healthy walk cannot answer.
#[test]
fn failed_evidence_warm_refuses_scoped_test_stub() -> Result<(), String> {
    use crate::analysis::test_grip_evidence::WarmPanicGuard;
    const SOURCE: &str = "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";
    let config = RiprConfig::default();
    let selector = TestStubSelector::parse_at("src/lib.rs:2")?;

    let control = scratch_stub_crate("warm-control", SOURCE)?;
    let healthy =
        resolve_test_stub(&control, &config, &selector).map_err(|error| format!("{error:?}"))?;
    assert!(healthy.outcome.is_ok(), "{:?}", healthy.outcome.err());
    let seam_id = analysis::inventory_diff_scoped_classified_seams_at_with_config(
        &control,
        &config,
        &[PathBuf::from("src/lib.rs")],
        &[],
    )?
    .classified
    .first()
    .map(|entry| entry.seam.id().as_str().to_string())
    .ok_or("fixture must classify a seam")?;
    assert!(inventory_entry_facts(&control, &config, "src/lib.rs", &seam_id).is_some());
    // #14369: the seam-id stub and the ambiguity validator classify the
    // file too, so they get the same guard; unarmed, both see the seam.
    let by_id = TestStubSelector::SeamId(seam_id.clone());
    let healthy =
        resolve_test_stub(&control, &config, &by_id).map_err(|error| format!("{error:?}"))?;
    assert!(healthy.outcome.is_ok(), "{:?}", healthy.outcome.err());
    let ambiguity = |root: &Path| {
        narrowed_ambiguity(
            root,
            &config,
            "src/lib.rs",
            "x >= 100",
            "several seams".to_string(),
            vec![seam_id.clone()],
            &mut None,
        )
    };
    let decision = ambiguity(&control);
    assert!(
        !matches!(decision, StubRouteDecision::Withheld { .. }),
        "unarmed, the candidate is validated: {decision:?}"
    );
    let _ = std::fs::remove_dir_all(&control);

    for point in [1u8, 2u8] {
        let root = scratch_stub_crate(&format!("warm-{point}"), SOURCE)?;
        let refused = {
            let _armed = WarmPanicGuard::arm(point);
            resolve_test_stub(&root, &config, &selector)
        };
        match refused {
            Err(TestStubError::Operational(message)) => {
                assert!(message.contains("test stub refused"), "{message}");
                assert!(message.contains("producer_failure"), "{message}");
            }
            other => return Err(format!("point {point}: expected refusal: {other:?}")),
        }
        let by_id_refused = {
            let _armed = WarmPanicGuard::arm(point);
            resolve_test_stub(&root, &config, &by_id)
        };
        let decision = {
            let _armed = WarmPanicGuard::arm(point);
            ambiguity(&root)
        };
        match by_id_refused {
            Err(TestStubError::Operational(message)) => {
                assert!(message.contains("test stub refused"), "{message}");
            }
            other => {
                return Err(format!(
                    "point {point}: expected seam-id refusal: {other:?}"
                ));
            }
        }
        assert!(
            matches!(decision, StubRouteDecision::Withheld { .. }),
            "point {point}: stand-in seams must not validate a route: {decision:?}"
        );
        let facts = {
            let _armed = WarmPanicGuard::arm(point);
            let stand_in = analysis::inventory_diff_scoped_classified_seams_at_with_config(
                &root,
                &config,
                &[PathBuf::from("src/lib.rs")],
                &[],
            )?;
            assert!(stand_in.evidence_incomplete(), "point {point}: not armed");
            let stand_in_id = stand_in
                .classified
                .first()
                .map(|entry| entry.seam.id().as_str().to_string())
                .ok_or("stand-in seams must still be listed")?;
            assert_eq!(stand_in_id, seam_id);
            inventory_entry_facts(&root, &config, "src/lib.rs", &stand_in_id)
        };
        assert!(facts.is_none(), "point {point}: stand-in class leaked");
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

/// #7290: `--at --kind` selects from a file parse, so a strongly-gripped
/// seam still yields a stub. The use case must still look up the
/// inventory class so the CLI can disclose it.
#[test]
fn at_kind_stub_discloses_a_strongly_gripped_inventory_class() -> Result<(), String> {
    const SOURCE: &str = "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn at_boundary_clamps() {\n        assert_eq!(clamp_to(100), 0);\n        assert_eq!(clamp_to(99), 99);\n        assert_eq!(clamp_to(500), 0);\n    }\n}\n";
    let root = scratch_stub_crate("strongly-gripped", SOURCE)?;
    let config = RiprConfig::default();
    let inventory = analysis::inventory_diff_scoped_classified_seams_at_with_config(
        &root,
        &config,
        &[PathBuf::from("src/lib.rs")],
        &[],
    )
    .map_err(|error| error.to_string())?;
    let fixture = inventory
        .classified
        .iter()
        .find(|entry| entry.seam.display_line() == 2)
        .ok_or_else(|| {
            format!(
                "fixture must classify the comparison on line 2: {:?}",
                inventory
                    .classified
                    .iter()
                    .map(|entry| (entry.seam.display_line(), entry.class.as_str()))
                    .collect::<Vec<_>>()
            )
        })?;
    assert_eq!(
        fixture.class,
        SeamGripClass::StronglyGripped,
        "fixture must already be strongly gripped before the stub lookup"
    );
    let selector = TestStubSelector::parse_at("src/lib.rs:2")?.with_kind("predicate")?;
    let resolution =
        resolve_test_stub(&root, &config, &selector).map_err(|error| format!("{error:?}"))?;
    let outcome_ok = resolution.outcome.is_ok();
    let grip = resolution.grip_class;
    let next_repair = resolution.next_repair;
    let _ = std::fs::remove_dir_all(&root);
    assert!(outcome_ok, "stub as scaffold stays ready");
    assert_eq!(grip, Some(SeamGripClass::StronglyGripped));
    assert!(
        next_repair.is_none(),
        "an optional scaffold admits no repair"
    );
    Ok(())
}

/// #8444 item 2 / #6298: `return_value` on a line without its own gap
/// gets a direct stub for that line or an explicit refusal, never a
/// nearest-gap substitute. Other `--kind` families still disclose
/// substitution (#6298).
#[test]
fn at_a_line_without_a_gap_names_the_nearest_gap_it_stubbed() -> Result<(), String> {
    const SOURCE: &str = "pub struct Size(pub u64);
impl Size {
    pub fn whole(&self, unit: u64) -> Option<u64> {
        if unit == 0 || self.0 % unit != 0 {
            return None;
        }
        Some(self.0 / unit)
    }
}
";
    let root = scratch_stub_crate("at-note", SOURCE)?;
    let config = RiprConfig::default();
    let resolve = |line: usize, family: &str| {
        let selector =
            TestStubSelector::parse_at(&format!("src/lib.rs:{line}"))?.with_kind(family)?;
        resolve_test_stub(&root, &config, &selector).map_err(|error| format!("{error:?}"))
    };
    let exact = resolve(7, "return_value")?;
    assert_eq!(exact.at_note, None, "an exact line match needs no note");
    assert!(exact.outcome.is_ok(), "{:?}", exact.outcome.err());
    assert_eq!(exact.seam_line, 7);

    let early = resolve(5, "return_value")?;
    assert!(early.at_note.is_none(), "return_value must not substitute");
    assert_eq!(early.seam_line, 5);
    assert!(
        early.outcome.is_ok(),
        "early return line stubs directly or refuses: {:?}",
        early.outcome.err()
    );

    let off = resolve(8, "return_value");
    assert!(
        off.is_err()
            || off
                .as_ref()
                .is_ok_and(|resolution| resolution.at_note.is_none()),
        "a closing line must not nearest-gap substitute: {off:?}"
    );
    assert!(
        match &off {
            Err(_) => true,
            Ok(resolution) => resolution.outcome.is_err(),
        },
        "no stubbable return_value on a closing brace: {off:?}"
    );

    let substituted = {
        let root = scratch_stub_crate(
            "at-note-predicate",
            "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n",
        )?;
        let selector = TestStubSelector::parse_at("src/lib.rs:3")?.with_kind("predicate")?;
        let resolution =
            resolve_test_stub(&root, &config, &selector).map_err(|error| format!("{error:?}"))?;
        let _ = std::fs::remove_dir_all(&root);
        resolution
    };
    assert!(
        substituted.at_note.is_some(),
        "predicate still discloses nearest-gap substitution"
    );
    assert!(substituted.at_off_target);
    assert!(!exact.at_off_target);
    if substituted.outcome.is_err() {
        return Err(format!(
            "predicate off-line still stubs: {:?}",
            substituted.outcome.as_ref().err()
        ));
    }
    let note = substituted
        .at_note
        .as_deref()
        .ok_or("missing substitution note")?;
    assert!(
        note.contains("src/lib.rs:3") && note.contains("src/lib.rs:2"),
        "{note}"
    );

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn return_value_direct_stub_refuses_a_discarded_binding_line() -> Result<(), String> {
    const SOURCE: &str = "pub fn f(x: i32) -> i32 {\n    let _unused = x + 1;\n    42\n}\n";
    let root = scratch_stub_crate("rv-discarded", SOURCE)?;
    let config = RiprConfig::default();
    let selector = TestStubSelector::parse_at("src/lib.rs:2")?.with_kind("return_value")?;
    let resolution = resolve_test_stub(&root, &config, &selector);
    let _ = std::fs::remove_dir_all(&root);
    match resolution {
        Err(TestStubError::NotFound(_)) => Ok(()),
        Ok(res) if res.outcome.is_err() => Ok(()),
        other => Err(format!(
            "discarded binding must not get a ready stub: {other:?}"
        )),
    }
}

/// #12713 (Option A): the direct `--kind return_value` stub for a probe
/// line with no inventory seam keeps the cfg-gated parent refusal the
/// shape path applies. An owner in `src/extra.rs`, declared from
/// `src/lib.rs` as `#[cfg(feature = "extra")] mod extra;`, refuses with
/// `owner_unsupported`; the same owner under a plain `mod extra;` stubs.
/// Passing no package root on the direct path makes the gated case stub.
#[test]
fn return_value_direct_stub_refuses_an_owner_under_a_cfg_gated_parent() -> Result<(), String> {
    // Line 3, a match arm result, holds no inventory `return_value` seam,
    // so `--at src/extra.rs:3 --kind return_value` takes the direct path.
    const EXTRA: &str = "pub fn pick(a: i32) -> i32 {\n    match a {\n        0 => 5,\n        _ => a * 2,\n    }\n}\n";
    let resolve = |label: &str, lib: &str| {
        let root = scratch_stub_crate(label, lib)?;
        std::fs::write(root.join("src/extra.rs"), EXTRA).map_err(|error| error.to_string())?;
        let selector = TestStubSelector::parse_at("src/extra.rs:3")?.with_kind("return_value")?;
        let resolution = resolve_test_stub(&root, &RiprConfig::default(), &selector)
            .map_err(|error| format!("{error:?}"));
        let _ = std::fs::remove_dir_all(&root);
        resolution
    };
    let gated = resolve(
        "rv-gated-parent",
        "#[cfg(feature = \"extra\")]\nmod extra;\n",
    )?;
    assert_eq!(gated.at_note, None, "the direct path never substitutes");
    assert_eq!(gated.seam_line, 3);
    match &gated.outcome {
        Err(refusal) if refusal.as_str() == "owner_unsupported" => {}
        other => {
            return Err(format!(
                "an owner under a cfg-gated parent must refuse: {other:?}"
            ));
        }
    }
    let plain = resolve("rv-plain-parent", "mod extra;\n")?;
    assert_eq!(plain.seam_line, 3);
    if let Err(refusal) = &plain.outcome {
        return Err(format!("the ungated control must stub: {refusal:?}"));
    }
    Ok(())
}

/// class is not the strongly-gripped omission case.
#[test]
fn at_kind_stub_on_an_open_gap_is_not_strongly_gripped() -> Result<(), String> {
    const SOURCE: &str = "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";
    let root = scratch_stub_crate("open-gap", SOURCE)?;
    let config = RiprConfig::default();
    let selector = TestStubSelector::parse_at("src/lib.rs:2")?.with_kind("predicate")?;
    let resolution =
        resolve_test_stub(&root, &config, &selector).map_err(|error| format!("{error:?}"))?;
    let outcome_ok = resolution.outcome.is_ok();
    let grip = resolution.grip_class;
    // This fixture has neither a tests/ layout nor a governed inline
    // module, so classification cannot admit a repair target (#8727).
    let next_repair = resolution.next_repair.is_none();
    let _ = std::fs::remove_dir_all(&root);
    assert!(outcome_ok, "an open gap still yields a stub: {grip:?}");
    assert!(next_repair, "--at --kind must not invent a repair route");
    assert_ne!(grip, Some(SeamGripClass::StronglyGripped));
    Ok(())
}

/// One classified gap whose repair route holds: an exact missing
/// boundary discriminator and a producer-owned integration test
/// proposal. `line` is display-only; `offset` must point at the seam
/// expression inside `source`.
fn repair_ready_entry(line: usize, offset: usize, owner: &str) -> ClassifiedSeam {
    use crate::analysis::new_test_target::{
        NewTestKind, NewTestProposalProvenance, NewTestTargetAdmission, NewTestTargetProposal,
    };
    use crate::analysis::seams::{ExpectedSink, RequiredDiscriminator};
    use crate::domain::MissingDiscriminatorFact;
    let mut entry = classified_at("src/lib.rs", line, SeamGripClass::WeaklyGripped);
    entry.seam = RepoSeam::new(
        "src/lib.rs",
        owner,
        SeamKind::PredicateBoundary,
        offset,
        line,
        "x >= 100",
        RequiredDiscriminator::BoundaryValue {
            description: "x >= 100".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry.evidence.seam_id = entry.seam.id().clone();
    entry
        .evidence
        .missing_discriminators
        .push(MissingDiscriminatorFact {
            value: "x >= 100".to_string(),
            reason: "observed values do not include the boundary case".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        });
    entry.evidence.new_test_target = Some(NewTestTargetAdmission {
        proposal: Some(NewTestTargetProposal {
            kind: NewTestKind::Integration,
            file: PathBuf::from("tests/clamp_tests.rs"),
            owner: owner.to_string(),
            provenance: NewTestProposalProvenance::ProducerOwned,
            workspace_identity: String::new(),
        }),
        region: None,
        blocker: None,
        owner_inline_region: None,
    });
    entry
}

const FREE_FN_SOURCE: &str =
    "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";
const IMPL_METHOD_SOURCE: &str = "pub struct Clamp;\nimpl Clamp {\n    pub fn clamp_to(&self, x: i32) -> i32 {\n        if x >= 100 { 0 } else { x }\n    }\n}\n";

fn seam_offset(source: &str) -> Result<usize, String> {
    source
        .find("x >= 100")
        .ok_or_else(|| "fixture source lost its seam expression".to_string())
}

/// #8727: a repair-ready stub names the repair journey it feeds — the
/// documented `ripr agent repair` start and the packet's admitted edit
/// surface. A free crate-root owner takes the producer-admitted
/// integration file, so the two independent derivations agree and no
/// divergence is carried.
#[test]
fn ambiguous_rows_share_one_bounded_evaluation_and_match_whole_file_guidance() -> Result<(), String>
{
    let config = RiprConfig::default();
    let file = Path::new("src/lib.rs");
    for functions in [8, 32] {
        let source: String = (0..functions)
            .map(|index| format!("pub fn enough_{index}(n: i32) -> bool {{ n >= {index} }}\n"))
            .collect();
        let root = scratch_stub_crate(&format!("stub-batch-{functions}"), &source)?;
        let oracle = analysis::inventory_file_guidance_at_with_config(&root, &config, file)?;
        oracle.require_complete_evidence("stub test oracle")?;
        if oracle.classified.len() < functions {
            return Err("fixture must contain unrelated classified seams".into());
        }
        let mut actual_ids = oracle
            .classified
            .iter()
            .map(|entry| entry.seam.id().as_str().to_owned());
        let a = actual_ids.next().ok_or("first fixture seam")?;
        let b = actual_ids.next().ok_or("second fixture seam")?;
        let missing = "absent-seam".to_owned();
        let rows = || -> Vec<PendingStubRoute> {
            [
                ("narrowed", true, vec![a.clone()]),
                ("ordered", false, vec![b.clone(), a.clone()]),
                ("missing", false, vec![missing.clone()]),
                (
                    "over-cap",
                    false,
                    vec!["excluded".to_owned(); AMBIGUOUS_VALIDATION_LIMIT + 1],
                ),
            ]
            .into_iter()
            .map(|(id, narrowed, candidates)| PendingStubRoute {
                finding_id: id.to_owned(),
                hidden: false,
                decision: PendingStubDecision::Ambiguous(AmbiguousLine {
                    old: OldCondition::Unstated,
                    file: Some(file.to_owned()),
                    candidates,
                    narrowed,
                    reason: "several seams".to_owned(),
                }),
            })
            .collect()
        };
        // Independent unbatched oracle: search the complete inventory
        // in each row's original order, as the prior producer did.
        let expected = rows()
            .into_iter()
            .map(|plan: PendingStubRoute| {
                let PendingStubDecision::Ambiguous(line) = plan.decision else {
                    return Err("expected an ambiguous fixture row".to_owned());
                };
                let decision = if line.candidates.len() > AMBIGUOUS_VALIDATION_LIMIT {
                    withheld_ambiguity(&line.reason)
                } else {
                    let outcomes = line
                        .candidates
                        .into_iter()
                        .map(|id| {
                            let outcome = oracle
                                .classified
                                .iter()
                                .find(|entry| entry.seam.id().as_str() == id)
                                .map(|entry| {
                                    seam_stub_outcome(&root, &config, entry, OldCondition::Unstated)
                                })
                                .unwrap_or(SeamStubOutcome::Missing);
                            (id, outcome)
                        })
                        .collect();
                    fold_seam_outcomes(outcomes, line.reason, line.narrowed)
                };
                Ok(StubRoute {
                    finding_id: plan.finding_id,
                    decision,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut preparations = 0;
        let selected = BTreeSet::from([a.clone(), b.clone(), missing.clone()]);
        analysis::evaluation_probe::reset();
        let result = finish_stub_routes(&root, &config, rows(), |path, choices| {
            preparations += 1;
            if path != Some(file) || choices != &selected {
                return Err("incorrect seam union".into());
            }
            classify_stub_choices(&root, &config, path, choices)
        });
        if result != expected || preparations != 1 || analysis::evaluation_probe::evaluated() != 2 {
            return Err(format!(
                "stub routes differed or repeated preparation for {functions} functions: {preparations} preparations, {} evaluated",
                analysis::evaluation_probe::evaluated()
            ));
        }
        std::fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[test]
fn next_repair_names_the_start_and_the_agreeing_surface() -> Result<(), String> {
    let root = scratch_stub_crate("next-repair-agree", FREE_FN_SOURCE)?;
    let entry = repair_ready_entry(2, seam_offset(FREE_FN_SOURCE)?, "clamp_to");
    let seam_id = entry.seam.id().as_str().to_string();
    let resolution = resolution_for(
        &root,
        &RiprConfig::default(),
        &entry,
        FREE_FN_SOURCE.to_string(),
        OldCondition::Unstated,
        None,
    );
    // #8727 review: filename agreement is the projection's own rule, but
    // the before phase's edit cage is the authority that must admit the
    // written test; an agreeing placement must pass the target predicate
    // the repair start itself uses.
    let stub = resolution
        .outcome
        .as_ref()
        .map_err(|refusal| format!("fixture seam must stub: {refusal:?}"))?;
    assert!(
        recommended_test_is_repair_edit_target(&entry),
        "an agreeing surface must be one the repair route admits"
    );
    let next = resolution
        .next_repair
        .ok_or("a repair-ready stub must name its repair journey")?;
    assert_eq!(
        next.start_command,
        format!(
            "ripr agent repair --root {} --seam-id {} --phase before",
            shell_arg(&bound_root(&root_path_display(&root))),
            shell_arg(&seam_id),
        ),
        "the start command must name the same seam and root"
    );
    assert_eq!(next.allowed_edit_surface, "tests/clamp_tests.rs");
    assert_eq!(
        next.placement_divergence, None,
        "a free owner lands the stub in the packet's own surface"
    );
    assert!(
        stub.placement
            .file()
            .ends_with(next.allowed_edit_surface.as_str()),
        "the admitted surface must cover the stub's placement file: {:?}",
        stub.placement.file()
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #8727: the divergence the two derivations actually permit. The
/// producer's target selection proposes an integration file, but an
/// `impl`-method owner is not one an integration test can name, so the
/// stub falls back to an inline module of the production file while the
/// repair packet admits only the integration file. Generation time must
/// name both files — the before phase's dirty-premise gate would
/// otherwise refuse the written stub without ever mentioning it.
#[test]
fn next_repair_warns_when_the_stub_lands_outside_the_packet_surface() -> Result<(), String> {
    let root = scratch_stub_crate("next-repair-diverge", IMPL_METHOD_SOURCE)?;
    let entry = repair_ready_entry(4, seam_offset(IMPL_METHOD_SOURCE)?, "Clamp::clamp_to");
    let resolution = resolution_for(
        &root,
        &RiprConfig::default(),
        &entry,
        IMPL_METHOD_SOURCE.to_string(),
        OldCondition::Unstated,
        None,
    );
    let stub = resolution
        .outcome
        .as_ref()
        .map_err(|refusal| format!("fixture seam must stub: {refusal:?}"))?;
    assert!(
        matches!(stub.placement, TestStubPlacement::NewInlineModule { .. }),
        "an impl-method owner keeps the stub inline: {:?}",
        stub.placement
    );
    let next = resolution
        .next_repair
        .ok_or("a repair-ready stub must name its repair journey")?;
    assert_eq!(next.allowed_edit_surface, "tests/clamp_tests.rs");
    let divergence = next
        .placement_divergence
        .ok_or("diverging placements must be named at generation time")?;
    assert_eq!(divergence.stub_file, "src/lib.rs");
    assert_eq!(divergence.packet_file, "tests/clamp_tests.rs");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #8727 fail-closed honesty: the stub producer does not wait on the
/// repair-packet flip, but the repair journey must. With no safe test
/// target the route is not eligible, so no start command is offered —
/// offering one would send the user into a refusal.
#[test]
fn next_repair_stays_silent_when_the_repair_route_is_not_eligible() -> Result<(), String> {
    let root = scratch_stub_crate("next-repair-ineligible", FREE_FN_SOURCE)?;
    let mut entry = repair_ready_entry(2, seam_offset(FREE_FN_SOURCE)?, "clamp_to");
    entry.evidence.new_test_target = None;
    let resolution = resolution_for(
        &root,
        &RiprConfig::default(),
        &entry,
        FREE_FN_SOURCE.to_string(),
        OldCondition::Unstated,
        None,
    );
    let outcome_ok = resolution.outcome.is_ok();
    let next_repair = resolution.next_repair;
    let _ = std::fs::remove_dir_all(&root);
    assert!(outcome_ok, "the stub itself does not wait on the flip");
    assert_eq!(
        next_repair, None,
        "no eligible repair route, no invented start command"
    );
    Ok(())
}

/// #8727 review: a seam whose class is configured off still yields a
/// ready stub (the producer does not gate on agent policy), but the
/// packet renderer refuses policy-omitted seams before producing any
/// packet, so the projected start command would only meet that refusal.
/// The same `AgentBriefPolicy::omission_reason_for_class` gate the packet
/// renderer applies must suppress the block.
#[test]
fn next_repair_stays_silent_when_the_class_is_configured_off() -> Result<(), String> {
    let root = scratch_stub_crate("next-repair-configured-off", FREE_FN_SOURCE)?;
    let entry = repair_ready_entry(2, seam_offset(FREE_FN_SOURCE)?, "clamp_to");
    let config = crate::config::tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
    let resolution = resolution_for(
        &root,
        &config,
        &entry,
        FREE_FN_SOURCE.to_string(),
        OldCondition::Unstated,
        None,
    );
    let outcome_ok = resolution.outcome.is_ok();
    let next_repair = resolution.next_repair;
    let _ = std::fs::remove_dir_all(&root);
    assert!(outcome_ok, "the stub itself does not wait on agent policy");
    assert_eq!(
        next_repair, None,
        "a policy-omitted seam must not be offered a repair start"
    );
    Ok(())
}

/// #11477 item 4: a committed `tests -> /elsewhere` link must not redirect
/// `agent stub --write`; a real `tests/` directory still receives the file.
#[cfg(unix)]
#[test]
fn write_test_stub_refuses_symlinked_tests_dir() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-stub-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(&ws).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    let stub = RustTestStub {
        placement: TestStubPlacement::NewIntegrationFile {
            file: PathBuf::from("tests/clamp_tests.rs"),
        },
        test_name: "clamp_to_boundary".to_string(),
        text: "#[test]\nfn t() {}\n".to_string(),
        already_present: false,
        fill_ins: Vec::new(),
        derived_inputs: Vec::new(),
        receiver_setup: None,
        input_setup: None,
        replaced_condition: None,
    };
    let resolution = TestStubResolution {
        seam_id: "seam".to_string(),
        owner: "clamp_to".to_string(),
        source: String::new(),
        outcome: Ok(stub.clone()),
        grip_class: None,
        at_note: None,
        at_off_target: false,
        next_repair: None,
        seam_line: 1,
        seam_expression: String::new(),
        weak_oracle_guidance: None,
        old_condition_unknown: false,
        was_scope: None,
    };
    std::os::unix::fs::symlink(&outside, ws.join("tests")).map_err(|e| e.to_string())?;
    let refused = write_test_stub(&ws, &resolution, &stub);
    let leaked = outside.join("clamp_tests.rs").exists();
    std::fs::remove_file(ws.join("tests")).map_err(|e| e.to_string())?;
    let written = write_test_stub(&ws, &resolution, &stub);
    let landed = ws.join("tests/clamp_tests.rs").exists();
    let _ = std::fs::remove_dir_all(&base);
    assert!(refused.is_err_and(|e| e.contains("resolves outside the workspace")));
    assert!(!leaked, "nothing may be written through the link");
    assert!(written.is_ok() && landed, "real tests/ dir must still work");
    Ok(())
}

/// #8727 review: the start command renders the selected root exactly as
/// the filesystem spells it. On Unix a `\` is an ordinary filename
/// character; rewriting it into a separator before binding would make
/// the pasted command target another directory (#4287). The unit form is
/// a plain string path — no checkout with such a name is created.
#[test]
fn next_repair_start_preserves_a_literal_backslash_unix_root() -> Result<(), String> {
    let root = Path::new("/tmp/team\\repo");
    let entry = repair_ready_entry(2, 0, "clamp_to");
    let stub = RustTestStub {
        placement: TestStubPlacement::NewIntegrationFile {
            file: PathBuf::from("tests/clamp_tests.rs"),
        },
        test_name: "clamp_to_boundary".to_string(),
        text: String::new(),
        already_present: false,
        fill_ins: Vec::new(),
        derived_inputs: Vec::new(),
        receiver_setup: None,
        input_setup: None,
        replaced_condition: None,
    };
    let next = next_repair_for(root, &RiprConfig::default(), &entry, &stub)
        .ok_or("a repair-ready stub must name its repair journey")?;
    if cfg!(unix) {
        assert!(
            next.start_command.contains("team\\repo"),
            "a literal backslash in a Unix root must survive: {}",
            next.start_command
        );
    } else {
        assert!(
            !next.start_command.contains("team\\repo"),
            "Windows treats `\\` as a separator: {}",
            next.start_command
        );
        assert!(
            next.start_command.contains("team/repo"),
            "the root must render with stable separators: {}",
            next.start_command
        );
    }
    Ok(())
}

/// #17235: a root package needs `-p` only when its own workspace's
/// `default-members` leaves it out.
#[test]
fn package_outside_default_members_names_only_an_excluded_root_package() -> Result<(), String> {
    let base = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = base.path();
    let package = "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\n";
    for (case, workspace, expected) in [
        (
            "excluded",
            "[workspace]\ndefault-members = [\"tools\"]\n",
            Some("pricing"),
        ),
        (
            "dot",
            "[workspace]\ndefault-members = [\"tools\", \".\"]\n",
            None,
        ),
        (
            "dot-slash",
            "[workspace]\ndefault-members = [\"./\"]\n",
            None,
        ),
        ("no-defaults", "[workspace]\nmembers = [\"tools\"]\n", None),
        ("no-workspace", "", None),
    ] {
        std::fs::write(root.join("Cargo.toml"), format!("{package}\n{workspace}"))
            .map_err(|error| error.to_string())?;
        assert_eq!(
            package_outside_default_members(root, Path::new("Cargo.toml")).as_deref(),
            expected,
            "{case}"
        );
    }
    // A virtual manifest has no package to name.
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\ndefault-members = [\"tools\"]\n",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(
        package_outside_default_members(root, Path::new("Cargo.toml")),
        None
    );
    Ok(())
}

/// #11978: the repair refusal's starter command is withheld when `--at` would
/// send it to another seam. The first field is not returned, so its own shape
/// is refused and `--at` on its line picks the returned field instead.
#[cfg(feature = "lang-rust")]
#[test]
fn no_test_route_refusal_withholds_an_off_target_stub_command() -> Result<(), String> {
    const SOURCE: &str = "pub struct P {\n    pub x: u32,\n}\npub struct Q {\n    pub y: u32,\n}\n\npub fn mk() -> Q {\n    let _p = P {\n        x: 1,\n    };\n    Q {\n        y: 2,\n    }\n}\n";
    let root = scratch_stub_crate("route-refusal-off-target", SOURCE)?;
    let config = RiprConfig::default();
    let (classified, _) = analysis::inventory_classified_seams_at_with_config(&root, &config)?;
    let refusal = |needle: &str| -> Result<String, String> {
        let mut entry = classified
            .iter()
            .find(|entry| {
                entry.seam.kind() == SeamKind::FieldConstruction
                    && entry.seam.expression().contains(needle)
            })
            .cloned()
            .ok_or_else(|| format!("no field seam for {needle}"))?;
        // A non-gap class hides the shape refusal from the classified check.
        entry.class = SeamGripClass::StronglyGripped;
        Ok(crate::app::task_first::no_test_route_refusal(
            &root,
            entry.seam.id().as_str(),
            Some(&entry),
            Some(SOURCE),
        ))
    };
    let unreturned = refusal("x: 1")?;
    assert!(!unreturned.contains("ripr agent stub"), "{unreturned}");
    assert!(
        unreturned.contains("Write the test by hand"),
        "{unreturned}"
    );
    let returned = refusal("y: 2")?;
    assert!(returned.contains("ripr agent stub"), "{returned}");
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

#[test]
fn suggested_new_test_run_command_selects_the_owning_package() -> Result<(), String> {
    let root = tempfile::tempdir().map_err(|err| format!("tempdir: {err}"))?;
    let root_path = root.path();
    std::fs::write(
        root_path.join("Cargo.toml"),
        "[package]\nname = \"rootpkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\
         [workspace]\nmembers = [\"crates/a\", \"crates/b\"]\ndefault-members = [\"crates/b\"]\n",
    )
    .map_err(|err| format!("root manifest: {err}"))?;
    for rel in [
        "crates/a/Cargo.toml",
        "crates/b/Cargo.toml",
        "backend/only/Cargo.toml",
    ] {
        let path = root_path.join(rel);
        std::fs::create_dir_all(path.parent().ok_or("manifest parent")?)
            .map_err(|err| format!("create parent: {err}"))?;
        let name = rel.replace(['/', '.'], "_");
        std::fs::write(
            &path,
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        )
        .map_err(|err| format!("write {rel}: {err}"))?;
    }

    for (test_file, expected) in [
        (
            "tests/t.rs",
            "cargo test --manifest-path Cargo.toml -p rootpkg wrap_boundary_test",
        ),
        (
            "./tests/t.rs",
            "cargo test --manifest-path Cargo.toml -p rootpkg wrap_boundary_test",
        ),
        (
            "././tests/t.rs",
            "cargo test --manifest-path Cargo.toml -p rootpkg wrap_boundary_test",
        ),
        (
            "crates/a/tests/t.rs",
            "cargo test --manifest-path crates/a/Cargo.toml wrap_boundary_test",
        ),
        (
            "backend/only/tests/t.rs",
            "cargo test --manifest-path backend/only/Cargo.toml wrap_boundary_test",
        ),
        (
            "backend/only/src/lib.rs",
            "cargo test --manifest-path backend/only/Cargo.toml wrap_boundary_test",
        ),
        // A non-standard root subdirectory still belongs to the root package.
        (
            "orphan/tests/t.rs",
            "cargo test --manifest-path Cargo.toml -p rootpkg wrap_boundary_test",
        ),
        // Parent escape is never turned into a shell manifest path.
        ("../outside/tests/t.rs", "cargo test wrap_boundary_test"),
    ] {
        assert_eq!(
            suggested_new_test_run_command(root_path, test_file, "wrap_boundary_test"),
            expected,
            "{test_file}"
        );
    }
    Ok(())
}

#[test]
fn suggested_new_test_run_command_omits_p_when_defaults_name_root_or_none_exist()
-> Result<(), String> {
    let root = tempfile::tempdir().map_err(|err| format!("tempdir: {err}"))?;
    let root_path = root.path();
    std::fs::write(
        root_path.join("Cargo.toml"),
        "[package]\nname = \"rootpkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\
         [workspace]\nmembers = [\".\"]\ndefault-members = [\".\"]\n",
    )
    .map_err(|err| format!("root manifest: {err}"))?;
    assert_eq!(
        suggested_new_test_run_command(root_path, "tests/t.rs", "t_one"),
        "cargo test --manifest-path Cargo.toml t_one"
    );

    // A virtual workspace manifest at root is not a package: fallback.
    std::fs::write(
        root_path.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/a\"]\n",
    )
    .map_err(|err| format!("virtual manifest: {err}"))?;
    assert_eq!(
        suggested_new_test_run_command(root_path, "tests/t.rs", "t_one"),
        "cargo test t_one"
    );
    Ok(())
}

#[test]
fn suggested_new_test_run_command_decodes_stable_paths_and_escapes_dash_manifests()
-> Result<(), String> {
    let root = tempfile::tempdir().map_err(|err| format!("tempdir: {err}"))?;
    let root_path = root.path();
    std::fs::write(
        root_path.join("Cargo.toml"),
        "[package]\nname = \"rootpkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\
         [workspace]\nmembers = [\"crates/b\"]\ndefault-members = [\"crates/b\"]\n",
    )
    .map_err(|err| format!("root manifest: {err}"))?;
    for (dir, name) in [
        ("crates/pricing%v2", "pricing_pct"),
        ("-pricing", "dash_pkg"),
    ] {
        let dir_path = root_path.join(dir);
        std::fs::create_dir_all(&dir_path).map_err(|err| format!("create {dir}: {err}"))?;
        std::fs::write(
            dir_path.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        )
        .map_err(|err| format!("write {dir} manifest: {err}"))?;
    }

    assert_eq!(
        suggested_new_test_run_command(
            root_path,
            "crates/pricing%25v2/tests/discount.rs",
            "discount_test"
        ),
        format!(
            "cargo test --manifest-path {} discount_test",
            crate::agent::loop_commands::shell_arg("crates/pricing%v2/Cargo.toml")
        )
    );
    assert_eq!(
        suggested_new_test_run_command(root_path, "-pricing/tests/discount.rs", "dash_test"),
        "cargo test --manifest-path ./-pricing/Cargo.toml dash_test"
    );
    Ok(())
}

/// Unix manifests whose names carry a literal backslash or non-UTF-8 bytes
/// must never be rewritten into a different path by `\` -> `/` or U+FFFD.
#[cfg(unix)]
#[test]
fn suggested_new_test_run_command_keeps_unix_backslash_and_non_utf8_manifests_honest()
-> Result<(), String> {
    use std::os::unix::ffi::OsStringExt;

    let root = tempfile::tempdir().map_err(|err| format!("tempdir: {err}"))?;
    let root_path = root.path();
    std::fs::write(root_path.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|err| format!("root manifest: {err}"))?;

    for (bytes, label) in [
        (b"crates/a\\b".to_vec(), "backslash"),
        (b"crates/nonutf8\xffpkg".to_vec(), "non-utf8"),
        (b"crates/plainutf8".to_vec(), "control"),
    ] {
        let dir = root_path.join(std::ffi::OsString::from_vec(bytes));
        std::fs::create_dir_all(&dir).map_err(|err| format!("create {label} dir: {err}"))?;
        std::fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"{label}_pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        )
        .map_err(|err| format!("write {label} manifest: {err}"))?;
    }

    // Literal backslash (`%5C` in stable path) survives in `--manifest-path`.
    assert_eq!(
        suggested_new_test_run_command(root_path, "crates/a%5Cb/tests/check.rs", "check_test"),
        format!(
            "cargo test --manifest-path {} check_test",
            crate::agent::loop_commands::shell_arg("crates/a\\b/Cargo.toml")
        )
    );

    // Non-UTF-8 byte (`%FF` in stable path) falls back to bare filter, never U+FFFD.
    assert_eq!(
        suggested_new_test_run_command(
            root_path,
            "crates/nonutf8%FFpkg/tests/check.rs",
            "check_test"
        ),
        "cargo test check_test"
    );

    // UTF-8 control still binds the owning manifest.
    assert_eq!(
        suggested_new_test_run_command(root_path, "crates/plainutf8/tests/check.rs", "check_test"),
        "cargo test --manifest-path crates/plainutf8/Cargo.toml check_test"
    );
    Ok(())
}

/// #21814: a condition written over two lines keeps its own refusal; the
/// unchanged condition above it is not stubbed instead.
#[test]
fn a_refused_condition_over_two_lines_is_not_replaced_by_another() -> Result<(), String> {
    let source = "pub fn grade(v: i64) -> i64 {\n    if v > 50 {\n        return 7;\n    }\n    if v\n        >= 0\n    {\n        return v;\n    }\n    0\n}\n";
    let root = scratch_stub_crate("two-line-refusal", source)?;
    let resolution = resolve_at_location(
        &root,
        &RiprConfig::default(),
        "src/lib.rs",
        6,
        Some("predicate"),
        &mut None,
        OldCondition::Unstated,
    );
    let _ = std::fs::remove_dir_all(&root);
    let resolution = resolution.map_err(|error| format!("{error:?}"))?;
    assert_eq!(resolution.seam_line, 5);
    assert_eq!(resolution.at_note, None);
    assert_eq!(
        resolution.outcome.err(),
        Some(TestStubRefusal::SameBoundaryOutput)
    );
    Ok(())
}
