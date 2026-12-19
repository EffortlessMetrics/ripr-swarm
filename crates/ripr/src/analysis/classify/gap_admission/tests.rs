#![cfg(not(ripr_lib_test_skip = "analysis::classify::gap_admission"))]
use super::*;
use std::path::PathBuf;

#[test]
fn projected_error_abstention_requires_an_asserted_call_entering_the_guard() -> Result<(), String> {
    let callee = "Decoder::parse";
    let matches = |assertion: &str| {
        compares_unwrapped_owner_error(
            assertion,
            callee,
            "Fault::Odd",
            "input",
            "input.len() % 2 != 0",
        )
    };
    for (assertion, expected) in [
        (
            r#"assert_eq!(Decoder::parse("a").unwrap_err(), Fault::Odd)"#,
            true,
        ),
        (
            r#"assert_eq!(Fault::Odd, Decoder::parse("abc").unwrap_err())"#,
            true,
        ),
        (
            r#"assert_eq!(Decoder::parse("é").unwrap_err(), Fault::Odd)"#,
            false,
        ),
        (
            r#"assert_eq!(Decoder::parse(value).unwrap_err(), Fault::Odd)"#,
            false,
        ),
        (
            r#"assert_eq!(Other::parse("a").unwrap_err(), Fault::Odd)"#,
            false,
        ),
        (
            r#"assert_eq!(Decoder::parse("a").unwrap_err(), Fault::Other)"#,
            false,
        ),
    ] {
        if matches(assertion) != expected {
            return Err(format!(
                "unexpected projected error evidence for {assertion}"
            ));
        }
    }
    Ok(())
}

fn stage(state: StageState, summary: &str) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, summary)
}

fn related(name: &str) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        line: 40,
        oracle: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::None,
        relation_reason: Some(RelationReason::DirectOwnerCall),
        relation_confidence: Some(RelationConfidence::High),
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

/// The serde `format_u8` shape: a feature-gated test whose loop
/// `assert_eq!` was refused, marked by the classifier.
fn marked() -> Finding {
    let yes = || stage(StageState::Yes, "yes");
    let mut activation = ActivationEvidence::default();
    activation
        .missing_discriminators
        .push(MissingDiscriminatorFact {
            value: "n == 100".to_string(),
            reason: "predicate boundary equality is not asserted".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });
    Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:gap-admission".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:gap-admission".to_string()),
                location: SourceLocation::new("src/lib.rs", 10, 1),
                owner: None,
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: None,
                after: None,
                expression: "n > 99".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            },
            class: ExposureClass::ReachableUnrevealed,
            ripr: RiprEvidence {
                reach: stage(StageState::Yes, "Related tests appear to reach owner"),
                infect: yes(),
                propagate: yes(),
                reveal: RevealEvidence {
                    observe: stage(StageState::No, ASSERTION_CONTEXT_UNESTABLISHED),
                    discriminate: stage(StageState::No, "unestablished"),
                },
            },
            confidence: 0.79,
            evidence: vec![
                "assertion not credited: `assert_eq!` in test_format_u8 at src/lib.rs:41: the test carries `#[cfg(feature = \"std\")]`".to_string(),
                REFUSALS_ARE_ANALYZER_LIMITS.to_string(),
            ],
            missing: vec!["No relevant oracle was detected".to_string()],
            flow_sinks: Vec::new(),
            activation,
            stop_reasons: Vec::new(),
            related_tests_matched_total: None,
            related_tests: vec![related("test_format_u8")],
            recommended_next_step: None,
            language: Some(LanguageId::Rust),
            language_status: None,
            owner_kind: None,
            static_limit_kind: None,
            changed_sink: None,
            observed_sink: None,
            oracle_alignment: None,
            alignment_reason: None,
            superseded_alignment_reason: None,
            source_currentness: SourceCurrentness::CandidateCurrent,
            base_line: None,
        }
}

#[test]
fn value_guard_refusal_limitation_edge_does_not_name_standard_macro() -> Result<(), String> {
    let mut finding = marked();
    finding.evidence = vec![
            "assertion not credited: `assert_eq!` in weighs at src/lib.rs:9: an earlier `if weight(2) > 1000 { return; }` spares the value the assertion expects, so whether the assertion runs depends on the value of `weight(2)`, which ripr does not evaluate".to_string(),
            REFUSALS_ARE_ANALYZER_LIMITS.to_string(),
        ];
    assert!(withhold_unsupported_gap(&mut finding));
    let edge = finding
        .evidence
        .iter()
        .find_map(|line| line.strip_prefix(LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX))
        .ok_or("missing limitation edge".to_string())?;
    assert!(edge.contains("conditional return"), "{edge}");
    assert!(!edge.contains("standard `assert_eq!`"), "{edge}");
    Ok(())
}

#[test]
fn analyzer_limit_refusals_withhold_the_gap_and_name_the_test() {
    let mut finding = marked();
    assert!(withhold_unsupported_gap(&mut finding));
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(finding.static_limit_kind, Some(LIMIT));
    assert_eq!(
        finding.stop_reasons,
        vec![StopReason::GapEvidenceUnresolved]
    );
    assert_eq!(finding.missing, vec![LIMIT.describe().to_string()]);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line == REFUSALS_ARE_ANALYZER_LIMITS),
        "the marker is consumed"
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("gap_withheld: reachable_unrevealed")),
        "{:?}",
        finding.evidence
    );
    assert_eq!(
        finding.recommended_next_step.as_deref(),
        Some(
            "ripr could not read whether the assertions in `test_format_u8` (src/lib.rs:40) run as the standard `assert_eq!`, so it does not report a gap. Check that one of them compares the changed value; add a test only if none does."
        )
    );
}

#[test]
fn a_read_limit_withholds_only_untyped_no_path_findings() {
    let mut finding = marked();
    finding.class = ExposureClass::NoStaticPath;
    finding.language = Some(LanguageId::TypeScript);
    finding.related_tests.clear();
    finding.confidence_basis = vec![
        ConfidenceCap::PreviewStagesNotModeled,
        ConfidenceCap::SyntaxFirstNoTypeResolution,
        ConfidenceCap::NoRelatedTest,
    ];
    assert!(withhold_read_limited_workspace_gap(
        &mut finding,
        2,
        512,
        2048
    ));
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.confidence_basis,
        vec![
            ConfidenceCap::PreviewStagesNotModeled,
            ConfidenceCap::SyntaxFirstNoTypeResolution,
            ConfidenceCap::DiscriminatorNotEstablished,
        ]
    );
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::TypescriptWorkspaceReadLimited)
    );
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_eq!(
        finding.stop_reasons,
        vec![StopReason::GapEvidenceUnresolved]
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| {
                step.contains("512-byte")
                    && step.contains("2048-byte")
                    && step.contains("RIPR_TS_MAX_FILE_READ_BYTES")
                    && step.contains("RIPR_TS_MAX_WORKSPACE_READ_BYTES")
            })
    );
    let withheld = finding.clone();
    assert!(!withhold_read_limited_workspace_gap(
        &mut finding,
        2,
        512,
        2048
    ));
    assert_eq!(finding, withheld);

    for class in [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ] {
        let mut observed = marked();
        observed.class = class;
        let before = observed.clone();
        assert!(!withhold_read_limited_workspace_gap(
            &mut observed,
            2,
            512,
            2048
        ));
        assert_eq!(observed, before);
    }

    for (unread_sources, existing_limit) in [
        (0, None),
        (2, Some(StaticLimitKind::MissingImportGraph)),
        (
            2,
            Some(StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated),
        ),
    ] {
        let mut unchanged = marked();
        unchanged.class = ExposureClass::NoStaticPath;
        unchanged.static_limit_kind = existing_limit;
        let before = unchanged.clone();
        assert!(!withhold_read_limited_workspace_gap(
            &mut unchanged,
            unread_sources,
            512,
            2048,
        ));
        assert_eq!(unchanged, before);
    }
}

#[test]
fn withholding_drops_the_gap_confidence_bonus_and_never_raises_a_score() {
    // reach/infect/propagate yes (0.2 each), observe/discriminate no
    // (0.02 each) score 0.64; reachable_unrevealed adds 0.15.
    let mut scored_as_gap = marked();
    assert!(withhold_unsupported_gap(&mut scored_as_gap));
    assert!((scored_as_gap.confidence - 0.64).abs() < 1e-6);

    let mut already_lower = marked();
    already_lower.confidence = 0.5;
    assert!(withhold_unsupported_gap(&mut already_lower));
    assert!((already_lower.confidence - 0.5).abs() < 1e-6);
}

#[test]
fn an_unmarked_refusal_keeps_the_gap() {
    // A local-shape refusal (`if` branch, uncalled closure) leaves no
    // marker: the runtime controls prove those gaps.
    let mut finding = marked();
    finding
        .evidence
        .retain(|line| line != REFUSALS_ARE_ANALYZER_LIMITS);
    assert!(!withhold_unsupported_gap(&mut finding));
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_eq!(finding.static_limit_kind, None);
}

#[test]
fn a_marker_without_the_refused_observe_keeps_the_gap_and_is_consumed() {
    let mut finding = marked();
    finding.ripr.reveal.observe = stage(
        StageState::No,
        "Related tests were found, but no assertion appears to observe the changed value, error, field, or effect",
    );
    assert!(!withhold_unsupported_gap(&mut finding));
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line == REFUSALS_ARE_ANALYZER_LIMITS)
    );
}

#[test]
fn an_existing_named_limit_and_non_gap_classes_are_untouched() {
    let mut named = marked();
    named.static_limit_kind = Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved);
    assert!(!withhold_unsupported_gap(&mut named));
    assert_eq!(named.class, ExposureClass::ReachableUnrevealed);

    for class in [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ] {
        let mut finding = marked();
        finding.class = class.clone();
        assert!(!withhold_unsupported_gap(&mut finding));
        assert_eq!(finding.class, class);
        assert_eq!(finding.static_limit_kind, None);
    }
}

#[test]
fn withholding_twice_adds_one_stop_reason() {
    let mut finding = marked();
    assert!(withhold_unsupported_gap(&mut finding));
    assert!(!withhold_unsupported_gap(&mut finding));
    assert_eq!(
        finding.stop_reasons,
        vec![StopReason::GapEvidenceUnresolved]
    );
}

const LOG_SOURCE: &str = r##"
    pub fn audit(amount: u32) {
        log::info!("audited {}", amount * 7);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        struct Capture(std::sync::Mutex<Vec<String>>);

        impl log::Log for Capture {
            fn enabled(&self, _: &log::Metadata) -> bool {
                true
            }
            fn log(&self, record: &log::Record) {
                self.0.lock().unwrap().push(record.args().to_string());
            }
            fn flush(&self) {}
        }

        fn capture() -> &'static Capture {
            let logger: &'static Capture = Box::leak(Box::new(Capture(Default::default())));
            log::set_logger(logger).unwrap();
            logger
        }

        #[test]
        fn audit_logs_the_scaled_amount() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["audited 42".to_string()]);
        }

        #[test]
        fn audit_runs() {
            audit(6);
        }

        #[test]
        fn audit_then_capture() {
            audit(6);
            let logger = capture();
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["audited 42".to_string()]);
        }

        #[test]
        fn audit_asserts_elsewhere() {
            let _logger = capture();
            audit(6);
            let total = 6 * 7;
            assert_eq!(total, 42);
        }

        static LOGGER: Capture = Capture(std::sync::Mutex::new(Vec::new()));

        #[test]
        fn audit_direct_install() {
            log::set_logger(&LOGGER).unwrap();
            audit(6);
            assert_eq!(*LOGGER.0.lock().unwrap(), vec!["audited 42".to_string()]);
        }

        fn capture_once() -> &'static Capture {
            static ONCE: std::sync::OnceLock<&'static Capture> = std::sync::OnceLock::new();
            ONCE.get_or_init(|| {
                let logger: &'static Capture = Box::leak(Box::new(Capture(Default::default())));
                let _ = log::set_logger(logger);
                logger
            })
        }

        #[test]
        fn audit_through_once_lock() {
            let logger = capture_once();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert!(lines.iter().any(|l| l == "audited 42"), "{lines:?}");
        }

        #[test]
        fn audit_again_after_late_capture() {
            audit(1);
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["audited 42".to_string()]);
        }

        #[test]
        fn audit_counts_lines() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines.len(), "audited 42".len());
        }

        #[test]
        fn audit_checks_line_width() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines.iter().next().map(String::len), Some(10));
        }

        #[test]
        fn audit_checks_install_result() {
            let installed = log::set_logger(&LOGGER);
            audit(6);
            assert_eq!(installed.is_ok(), true);
        }

        fn silence() -> &'static str {
            log::set_logger(&LOGGER).ok();
            "six"
        }

        struct Plain(std::sync::Mutex<Vec<String>>);

        static RAW: Plain = Plain(std::sync::Mutex::new(Vec::new()));

        fn install_plain() -> &'static Plain {
            log::set_logger(&RAW).ok();
            &RAW
        }

        #[test]
        fn audit_with_plain_store() {
            let store = install_plain();
            audit(6);
            assert_eq!(*store.0.lock().unwrap(), vec!["audited 42".to_string()]);
        }

        #[test]
        fn audit_with_helper_value() {
            let word = silence();
            audit(6);
            assert_eq!(word, "six");
        }

        mod other {
            pub fn audit(_amount: u32) {}
        }

        #[test]
        fn audit_path_call() {
            let logger = capture();
            other::audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["audited 42".to_string()]);
        }

        #[test]
        fn audit_asserts_before_call() {
            let logger = capture();
            assert_eq!(*logger.0.lock().unwrap(), vec!["audited 42".to_string()]);
            audit(6);
        }

        #[test]
        fn audit_counts_through_a_binding() {
            let logger = capture();
            audit(6);
            let n = logger.0.lock().unwrap().len();
            assert_eq!(n.to_string(), "audited 1");
        }

        #[test]
        fn audit_checks_prefix() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines[0].starts_with("audited "), true);
        }

        #[test]
        fn audit_shadows_the_store() {
            let logger = capture();
            audit(6);
            let logger = 5;
            assert_eq!(logger.to_string(), "audited 5");
        }

        #[test]
        fn audit_quote_in_comment() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, expected_lines() /* "audited " */);
        }

        #[test]
        fn audit_through_super() {
            let logger = capture();
            super::audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["audited 42".to_string()]);
        }

        #[test]
        fn audit_not_equal() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_ne!(lines, vec!["audited 0".to_string()]);
        }

        #[test]
        fn audit_raw_quoted() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec![r#"before "audited 42" after"#.to_string()]);
        }

        #[test]
        fn audit_cooked_quoted() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["before \"audited 42\" after".to_string()]);
        }

        #[test]
        fn audit_split_literals() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["audited 42".to_string(), ": ok".to_string()]);
        }

        #[test]
        fn audit_nested_comment() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["other" /* a /* b */ "audited 42" */]);
        }

        static UNRELATED: Capture = Capture(std::sync::Mutex::new(Vec::new()));

        fn capture_other() -> &'static Capture {
            log::set_logger(&LOGGER).ok();
            &UNRELATED
        }

        #[test]
        fn audit_with_other_logger() {
            let logger = capture_other();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, vec!["audited 42".to_string()]);
        }

        #[test]
        fn audit_diagnostic_only() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert_eq!(lines, Vec::<String>::new(), "audited ");
        }

        #[test]
        fn audit_relational() {
            let logger = capture();
            audit(6);
            let lines = logger.0.lock().unwrap().clone();
            assert!(lines.contains(&"audited 42".to_string()));
        }
    }
    "##;

fn log_index() -> RustIndex {
    let facts = crate::analysis::rust_index::summarize_file(
        PathBuf::from("src/lib.rs"),
        LOG_SOURCE.to_string(),
    );
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.iter().cloned());
    index.extend_tests(facts.tests.iter().cloned());
    index.insert_file_only(PathBuf::from("src/lib.rs"), facts);
    index
}

/// The cell-0096 shape: a weakly exposed `log::info!` record with one
/// related test of the given name.
fn log_finding(test: &str, expression: &str) -> Finding {
    let mut finding = marked();
    finding.class = ExposureClass::WeaklyExposed;
    finding.probe.family = ProbeFamily::SideEffect;
    finding.probe.expression = expression.to_string();
    finding.evidence.clear();
    finding.related_tests = vec![related(test)];
    finding
}

const AUDIT_LOG: &str = "log::info!(\"audited {}\", amount * 7);";

#[test]
fn captured_log_owner_resolution_follows_semantic_refusal_per_consultation() -> Result<(), String> {
    let index = log_index();
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "audit_through_once_lock")
        .ok_or("captured-log test fixture missing")?;
    let assertion = test
        .assertions
        .iter()
        .find(|assertion| assertion.text.contains(".iter().any("))
        .ok_or("exact membership assertion missing")?;
    let calls = std::cell::Cell::new(0);
    let resolve = || {
        calls.set(calls.get() + 1);
        Some("audit")
    };
    for expression in ["n >= 10", "log::info!(\"{}\", amount)"] {
        assert!(!assertion_confirms_captured_log_exact_membership(
            expression, test, assertion, resolve, &index,
        ));
    }
    assert_eq!(
        calls.get(),
        0,
        "semantic refusals must not resolve the owner"
    );
    for expected in 1..=2 {
        assert!(assertion_confirms_captured_log_exact_membership(
            AUDIT_LOG, test, assertion, resolve, &index,
        ));
        assert_eq!(
            calls.get(),
            expected,
            "each applicable consultation resolves"
        );
    }
    assert!(!assertion_confirms_captured_log_exact_membership(
        AUDIT_LOG,
        test,
        assertion,
        || None,
        &index,
    ));
    Ok(())
}

#[test]
fn a_captured_log_assertion_withholds_the_gap_under_its_own_limit() {
    let index = log_index();
    for test in [
        "audit_logs_the_scaled_amount",
        "audit_direct_install",
        "audit_again_after_late_capture",
        "audit_through_once_lock",
        "audit_through_super",
    ] {
        let mut finding = log_finding(test, AUDIT_LOG);
        assert!(
            withhold_log_capture_gap(&mut finding, &index, Some("audit")),
            "{test}"
        );
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{test}");
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustLogCaptureUnresolved),
            "{test}"
        );
        assert_eq!(
            finding.stop_reasons,
            vec![StopReason::GapEvidenceUnresolved],
            "{test}"
        );
        assert!(finding.activation.missing_discriminators.is_empty());
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains(&format!("`{test}`"))),
            "{test}: {:?}",
            finding.recommended_next_step
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.contains(LOG_FIRST_UNRESOLVED_EDGE)),
            "{test}"
        );
    }
}

#[test]
fn exact_membership_any_on_captured_log_matches_template_with_one_literal() {
    let index = log_index();
    let mut confirmed = false;
    for test in index
        .tests()
        .iter()
        .filter(|test| test.name == "audit_through_once_lock")
    {
        for assertion in test
            .assertions
            .iter()
            .filter(|assertion| assertion.text.contains(".iter().any("))
        {
            assert!(matches!(assertion.kind, OracleKind::ExactValue));
            assert!(assertion_confirms_captured_log_exact_membership(
                AUDIT_LOG,
                test,
                assertion,
                || Some("audit"),
                &index,
            ));
            confirmed = true;
        }
    }
    assert!(
        confirmed,
        "audit_through_once_lock membership fixture missing"
    );
}

#[test]
fn relational_contains_on_captured_log_does_not_confirm_membership() {
    let index = log_index();
    let mut checked = false;
    for test in index
        .tests()
        .iter()
        .filter(|test| test.name == "audit_relational")
    {
        for assertion in test
            .assertions
            .iter()
            .filter(|assertion| assertion.text.contains(".contains("))
        {
            assert!(!assertion_confirms_captured_log_exact_membership(
                AUDIT_LOG,
                test,
                assertion,
                || Some("audit"),
                &index,
            ));
            let mut finding = log_finding("audit_relational", AUDIT_LOG);
            assert!(!withhold_log_capture_gap(
                &mut finding,
                &index,
                Some("audit")
            ));
            checked = true;
        }
    }
    assert!(checked, "audit_relational contains fixture missing");
}

#[test]
fn template_fragments_need_static_text_in_order() {
    assert_eq!(log_template("log::info!(\"{}: {}\", a, b);"), None);
    let template = log_template("log::info!(\"audited {}: ok\", a);");
    assert_eq!(
        template,
        Some(LogTemplate {
            fragments: vec!["audited ".to_string(), ": ok".to_string()],
            anchored_start: true,
            anchored_end: true,
        })
    );
    let matches = |expression: &str, literal: &str| {
        log_template(expression).is_some_and(|template| template.matches(literal))
    };
    let both_ends = "log::info!(\"audited {}: ok\", a);";
    assert!(matches(both_ends, "audited 42: ok"));
    assert!(!matches(both_ends, "unaudited 42: ok"));
    assert!(!matches(both_ends, "audited 42: okay"));
    // A nested macro's template is never read as the record's own.
    let spaced = "log::info! (\"finished {}\", format!(\"audited {}\", n));";
    assert!(matches(spaced, "finished 7"));
    assert!(!matches(spaced, "audited 7"));
    assert_eq!(
        log_template("log::info! { \"finished {}\", format!(\"audited {}\", n) }"),
        None
    );
    // Escapes compare as decoded text, so an edge escape still anchors
    // that edge and a mid-template escape is not a wildcard.
    let quoted_edges = "log::info!(\"\\\"audited {}\\\"\", n);";
    assert!(matches(quoted_edges, "\"audited 42\""));
    assert!(!matches(quoted_edges, "unaudited 42"));
    let newline_end = "log::info!(\"audited {}\\n\", n);";
    assert!(matches(newline_end, "audited 42\n"));
    assert!(!matches(newline_end, "audited 42"));
    assert!(!matches("log::info!(\"audited\\n \");", "audited by bob"));
    assert!(!matches(
        "log::info!(\" \\taudited {}\", n);",
        "unaudited 42"
    ));
    assert!(!matches(
        "log::info!(\"audited\\n{}\", n);",
        "audited by bob"
    ));
    assert!(!matches(
        "log::info!(\"audited\\tuser {}\", n);",
        "audited by user 1"
    ));
    // Whitespace at an edge anchors that edge too.
    assert!(matches(
        "log::info!(\" {} audited {}\", a, b);",
        "  audited 42"
    ));
    assert!(!matches(
        "log::info!(\" {} audited {}\", a, b);",
        "x  audited 42"
    ));
    assert!(matches(
        "log::info!(\"{} audited {} \", a, b);",
        "x audited 42 "
    ));
    assert!(!matches(
        "log::info!(\"{} audited {} \", a, b);",
        "x audited 42 y"
    ));
    // A named or positional argument used twice is not bound; used once,
    // it is an ordinary placeholder.
    assert_eq!(log_template("log::info!(\"{0} audited {0}\", u);"), None);
    assert_eq!(log_template("log::info!(\"{who} audited {who:?}\");"), None);
    assert!(matches(
        "log::info!(\"{who} audited {what}\");",
        "alice audited 4"
    ));
    // Named and positional placeholders together, or a width or precision
    // taken from an argument, may tie two placeholders as well.
    assert_eq!(log_template("log::info!(\"{who} audited {0}\", n);"), None);
    assert_eq!(log_template("log::info!(\"{} audited {x}\", x = v);"), None);
    for template in [
        "{:.*} rows {1}",
        "{:1$} id {}",
        "{:w$} by {w}",
        "{0:>width$} {width}",
    ] {
        let expression = format!("log::info!(\"audit {template}\", a, b);");
        assert_eq!(log_template(&expression), None, "{template}");
    }
    assert!(matches(
        "log::info!(\"{:>8} audited {:.2}\", a, b);",
        "alice audited 4.00"
    ));
    assert_eq!(log_template("log::info!(\"{} audited {0}\", u);"), None);
    assert_eq!(log_template("log::info!(\"{0} audited {:?}\", u);"), None);
    assert!(matches(
        "log::info!(\"{} audited {1}\", a, b);",
        "alice audited bob"
    ));
    // A `format!` template in the assertion is not asserted text.
    assert!(
        string_literal_contents("vec![format!(\"map {}\", m), \"map {}\".into()]")
            .iter()
            .eq(["map {}"])
    );
    assert!(string_literal_contents("format_args!(\"a {}\", b)").is_empty());
    for code in [
        "format!(r\"a {}\", b)",
        "format!(r#\"a {}\"#, b)",
        "std::format! (\"a {}\", b)",
        "format![\"a {}\", b]",
        "format!{\"a {}\", b}",
        "format !(\"a {}\", b)",
        "format!(r##\"a {}\"##, b)",
    ] {
        assert!(string_literal_contents(code).is_empty(), "{code}");
    }
    assert!(
        string_literal_contents("informat(\"a {}\")")
            .iter()
            .eq(["a {}"])
    );
    // An escape that is not decoded leaves the template unbound.
    assert_eq!(log_template("log::info!(\"\\u{61}udited {}\", n);"), None);
    // A raw template is not read; the gap stays.
    assert_eq!(log_template("log::info!(r\"audited {}\", n);"), None);
    assert!(matches(
        "log::info!(\"{} audited {}\", a, b);",
        "x audited 42"
    ));
    assert!(matches("log::info!(\"audited\");", "audited"));
    assert!(!matches("log::info!(\"audited\");", "audited 42"));
    // A cooked template binds the same text in a raw or cooked literal.
    let quoted = "log::info!(\"before \\\"audited {}\\\" after\", amount * 7);";
    assert!(matches(quoted, "before \"audited 42\" after"));
    assert_eq!(
        string_literal_contents(
            "x(r#\"before \"audited 42\" after\"#, \"before \\\"audited 42\\\" after\")"
        ),
        vec!["before \"audited 42\" after".to_string(); 2]
    );
    let ordered = ["audited".to_string(), "42".to_string()];
    assert!(contains_in_order("audited 42", &ordered));
    let reversed = ["42".to_string(), "audited".to_string()];
    assert!(!contains_in_order("audited 42", &reversed));
    let repeated = ["audited".to_string(), "audited".to_string()];
    assert!(!contains_in_order("audited 42", &repeated));
}

#[test]
fn a_targeted_or_keyed_record_binds_its_own_template() {
    let index = log_index();
    for expression in [
        "log::info!(target: \"audit\", \"audited {}\", amount * 7);",
        "log::info!(user = \"bob\"; \"audited {}\", amount * 7);",
        "log::info!(target: \"audit\", \"audited {}\", /* ; */ amount * 7);",
        "log::info!(ch = ';'; \"audited {}\", amount * 7);",
        "log::info!(ch = ','; \"audited {}\", amount * 7);",
        "log::info!(/* lead, ; */ \"audited {}\", amount * 7);",
        "log::info!(target: \"a;b\", user = \"bob\"; \"audited {}\", amount * 7);",
    ] {
        let mut finding = log_finding("audit_logs_the_scaled_amount", expression);
        assert!(
            withhold_log_capture_gap(&mut finding, &index, Some("audit")),
            "{expression}"
        );
    }
    // A raw and a cooked literal of the same text bind alike.
    for test in ["audit_raw_quoted", "audit_cooked_quoted"] {
        let mut quoted = log_finding(
            test,
            "log::info!(\"before \\\"audited {}\\\" after\", amount * 7);",
        );
        assert!(
            withhold_log_capture_gap(&mut quoted, &index, Some("audit")),
            "{test}"
        );
    }
    // The fragments must sit in one literal: a record split across
    // two expected lines is not this record's text.
    let mut split = log_finding(
        "audit_split_literals",
        "log::info!(\"audited {}: ok\", amount * 7);",
    );
    assert!(!withhold_log_capture_gap(&mut split, &index, Some("audit")));
}

#[test]
fn an_uncaptured_or_misordered_log_test_keeps_the_gap() {
    let index = log_index();
    for test in [
        "audit_runs",
        "audit_then_capture",
        "audit_asserts_elsewhere",
        "audit_counts_lines",
        "audit_checks_install_result",
        "audit_with_helper_value",
        "audit_path_call",
        "audit_asserts_before_call",
        "audit_relational",
        "audit_checks_line_width",
        "audit_counts_through_a_binding",
        "audit_checks_prefix",
        "audit_shadows_the_store",
        "audit_quote_in_comment",
        "audit_not_equal",
        "audit_nested_comment",
        "audit_with_other_logger",
        "audit_with_plain_store",
        "audit_diagnostic_only",
    ] {
        let mut finding = log_finding(test, AUDIT_LOG);
        assert!(
            !withhold_log_capture_gap(&mut finding, &index, Some("audit")),
            "{test}"
        );
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{test}");
        assert_eq!(finding.static_limit_kind, None, "{test}");
    }
}

#[test]
fn only_a_qualified_log_record_on_a_free_owner_is_withheld() {
    let index = log_index();
    let test = "audit_logs_the_scaled_amount";
    let mut bare = log_finding(test, "info!(\"audited {}\", amount * 7);");
    assert!(!withhold_log_capture_gap(&mut bare, &index, Some("audit")));
    let mut println = log_finding(test, "log::println!(\"{}\", amount * 7);");
    assert!(!withhold_log_capture_gap(
        &mut println,
        &index,
        Some("audit")
    ));
    let mut method = log_finding(test, AUDIT_LOG);
    assert!(!withhold_log_capture_gap(&mut method, &index, None));
    let mut other_owner = log_finding(test, AUDIT_LOG);
    assert!(!withhold_log_capture_gap(
        &mut other_owner,
        &index,
        Some("report")
    ));
    let mut predicate = log_finding(test, AUDIT_LOG);
    predicate.probe.family = ProbeFamily::Predicate;
    assert!(!withhold_log_capture_gap(
        &mut predicate,
        &index,
        Some("audit")
    ));
    let mut gap = log_finding(test, AUDIT_LOG);
    gap.class = ExposureClass::ReachableUnrevealed;
    assert!(!withhold_log_capture_gap(&mut gap, &index, Some("audit")));
    let mut limited = log_finding(test, AUDIT_LOG);
    limited.static_limit_kind = Some(StaticLimitKind::Metaprogramming);
    assert!(!withhold_log_capture_gap(
        &mut limited,
        &index,
        Some("audit")
    ));
    let mut other_record = log_finding(test, "log::info!(\"finished {}\", amount);");
    assert!(!withhold_log_capture_gap(
        &mut other_record,
        &index,
        Some("audit")
    ));
    let mut target_prefix = log_finding(
        test,
        "log::info!(target: \"audited\", \"finished {}\", amount);",
    );
    assert!(!withhold_log_capture_gap(
        &mut target_prefix,
        &index,
        Some("audit")
    ));
    let mut identifier_fragment = log_finding(test, "log::warn!(\"lines\");");
    assert!(!withhold_log_capture_gap(
        &mut identifier_fragment,
        &index,
        Some("audit")
    ));
    let mut out_of_order = log_finding(test, "log::info!(\"42{}audited\", amount);");
    assert!(!withhold_log_capture_gap(
        &mut out_of_order,
        &index,
        Some("audit")
    ));
    let mut inner_text = log_finding(test, "log::info!(\"dited {}\", amount);");
    assert!(!withhold_log_capture_gap(
        &mut inner_text,
        &index,
        Some("audit")
    ));
    let mut punctuation_only = log_finding(test, "log::info!(\"{}: {}\", a, b);");
    assert!(!withhold_log_capture_gap(
        &mut punctuation_only,
        &index,
        Some("audit")
    ));
    let mut no_static_text = log_finding(test, "log::info!(\"{}\", amount * 7);");
    assert!(!withhold_log_capture_gap(
        &mut no_static_text,
        &index,
        Some("audit")
    ));
    let mut name_only = log_finding(test, AUDIT_LOG);
    name_only.related_tests[0].relation_reason = Some(RelationReason::SameTestFile);
    assert!(!withhold_log_capture_gap(
        &mut name_only,
        &index,
        Some("audit")
    ));
    let mut tracing = log_finding(test, "tracing::warn!(\"audited {}\", amount * 7);");
    assert!(!withhold_log_capture_gap(
        &mut tracing,
        &index,
        Some("audit")
    ));
}

#[test]
fn a_panic_macro_is_read_by_its_own_name() {
    let spans = |code: &str| {
        panic_macro_arguments(code, 0)
            .into_iter()
            .map(|range| code[range].to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(spans("panic!(f(1));"), ["(f(1))"]);
    assert_eq!(spans("std::panic! [x];"), ["[x]"]);
    assert_eq!(spans("assert!(cols > 0);"), ["(cols > 0)"]);
    assert_eq!(spans("debug_assert!(cols > 0);"), ["(cols > 0)"]);
    for code in [
        "let panic = 1;",
        "my_panic!(x);",
        "if todo != 0 {",
        "let ok = !panic;",
        "panic!(unclosed",
    ] {
        assert!(spans(code).is_empty(), "{code}");
    }
    // Only invocations at or after the start offset count.
    assert!(panic_macro_arguments("panic!(a); x", 3).is_empty());
}

const PANIC_SOURCE: &str = r#"pub fn row(index: usize) -> usize {
        if index >= 100 {
            panic!("index past the end");
        }
        index / 4
    }

    #[test]
    #[should_panic]
    fn bare() { row(100); }

    #[test]
    #[should_panic(expected = "past the")]
    fn owned_message() { row(100); }

    #[test]
    #[should_panic(expected = "grid needs columns")]
    fn foreign_message() { row(100); }

    #[test]
    #[should_panic(expected = "")]
    fn empty_message() { row(100); }

    #[test]
    fn plain() { row(100); }
    "#;

#[test]
fn a_should_panic_test_expects_the_owner_panic_only_when_the_message_matches() {
    let facts = crate::analysis::rust_index::summarize_file(
        PathBuf::from("src/lib.rs"),
        PANIC_SOURCE.to_string(),
    );
    let owner_literals = vec!["index past the end".to_string()];
    let expects = |name: &str| {
        facts
            .tests
            .iter()
            .find(|test| test.name == name)
            .map(|test| expects_owner_panic(test, &owner_literals))
    };
    assert_eq!(expects("bare"), Some(true));
    assert_eq!(expects("owned_message"), Some(true));
    assert_eq!(expects("foreign_message"), Some(false));
    assert_eq!(expects("empty_message"), Some(true));
    assert_eq!(expects("plain"), Some(false));
}

/// A test whose one line holds `calls` distinct callees.
fn budget_index(calls: usize) -> (RustIndex, RelatedTest) {
    let line: String = (0..calls).map(|i| format!("h{i}();")).collect();
    let facts = crate::analysis::rust_index::summarize_file(
        PathBuf::from("src/lib.rs"),
        format!("#[test]\nfn wide() {{\n    {line}\n}}\n"),
    );
    let mut related = related("wide");
    related.line = facts
        .tests
        .iter()
        .find(|test| test.name == "wide")
        .map_or(0, |test| test.start_line);
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.iter().cloned());
    index.extend_tests(facts.tests.iter().cloned());
    index.insert_file_only(PathBuf::from("src/lib.rs"), facts);
    (index, related)
}

#[test]
fn a_related_test_line_at_the_call_budget_withholds_a_gap_and_names_an_unknown() {
    let budget = crate::analysis::extract::MAX_CALL_FACTS_PER_LINE;
    let finding_for = |class: ExposureClass, related: &RelatedTest| {
        let mut finding = marked();
        finding.class = class;
        finding.evidence.clear();
        finding.related_tests = vec![related.clone()];
        finding
    };
    // One under the budget: nothing may have been dropped.
    let (under, related_under) = budget_index(budget - 1);
    let mut finding = finding_for(ExposureClass::ReachableUnrevealed, &related_under);
    assert!(!withhold_call_budget_gap(&mut finding, &under));
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_eq!(finding.static_limit_kind, None);

    // Wide fixtures hold exactly the budget, then past it.
    for calls in [budget, budget + 40] {
        let (index, related) = budget_index(calls);
        // Gap classes become `static_unknown` and drop the absence claim.
        for class in [
            ExposureClass::ReachableUnrevealed,
            ExposureClass::WeaklyExposed,
        ] {
            let mut finding = finding_for(class, &related);
            assert!(withhold_call_budget_gap(&mut finding, &index), "{calls}");
            assert_eq!(finding.class, ExposureClass::StaticUnknown);
            assert_eq!(
                finding.static_limit_kind,
                Some(StaticLimitKind::RustCallFactBudget)
            );
            assert!(finding.activation.missing_discriminators.is_empty());
            assert!(
                finding
                    .stop_reasons
                    .contains(&StopReason::GapEvidenceUnresolved)
            );
        }
        // Unknown classes keep their class and gain the reason.
        for class in [
            ExposureClass::InfectionUnknown,
            ExposureClass::PropagationUnknown,
            ExposureClass::StaticUnknown,
        ] {
            let mut finding = finding_for(class.clone(), &related);
            finding.missing = vec![
                "No relevant oracle was detected".to_string(),
                "No strong discriminator was detected".to_string(),
                "No exact error variant discriminator was detected".to_string(),
                "No detected boundary input for the changed predicate".to_string(),
                format!("{MISSING_DISCRIMINATOR_VALUE_PREFIX}n == 100"),
                "keep this unrelated line".to_string(),
            ];
            finding.recommended_next_step = Some("Add a test with input n == 100".to_string());
            assert!(!finding.activation.missing_discriminators.is_empty());
            finding.related_tests[0].miss = Some(RelatedTestMiss::NoAssertion);
            assert!(withhold_call_budget_gap(&mut finding, &index), "{calls}");
            assert_eq!(finding.class, class);
            assert_eq!(
                finding.static_limit_kind,
                Some(StaticLimitKind::RustCallFactBudget)
            );
            // Call-derived absence claims are dropped or qualified; the
            // rest of the missing evidence stays.
            assert!(
                finding
                    .missing
                    .contains(&"keep this unrelated line".to_string())
            );
            assert!(finding.missing.iter().all(|line| !line.starts_with("No ")));
            assert!(finding.missing.iter().any(|line| line.contains("per line")));
            assert!(finding.activation.missing_discriminators.is_empty());
            assert!(
                finding
                    .recommended_next_step
                    .as_deref()
                    .is_some_and(
                        |step| step.contains("per-line call budget") && !step.contains("n == 100")
                    )
            );
            for call_derived in [
                RelatedTestMiss::NoCallPath,
                RelatedTestMiss::NoAssertion,
                RelatedTestMiss::MissingInput,
                RelatedTestMiss::AssertionNotObserving,
            ] {
                let mut again = finding_for(class.clone(), &related);
                again.related_tests[0].miss = Some(call_derived);
                assert!(withhold_call_budget_gap(&mut again, &index));
                assert_eq!(
                    again.related_tests[0].miss,
                    Some(RelatedTestMiss::ObservationUnconfirmed),
                    "{call_derived:?}"
                );
            }
            // #5563: an examined-only row on the saturated test joins the
            // decision set exactly as the old miss rewrite made it
            // eligible, and a contributing row's membership is unchanged.
            let mut examined = finding_for(class.clone(), &related);
            examined.related_tests[0].miss = Some(RelatedTestMiss::AssertionNotObserving);
            examined.related_tests[0].role = crate::domain::RelatedTestRole::ExaminedOnly;
            assert_eq!(examined.oracle_related_tests().count(), 0);
            assert!(withhold_call_budget_gap(&mut examined, &index));
            assert_eq!(examined.oracle_related_tests().count(), 1);
            assert_eq!(
                examined.related_tests[0].miss,
                Some(RelatedTestMiss::ObservationUnconfirmed)
            );
            let witness = crate::domain::DiagnosticWitness::from_finding(&examined);
            let mut as_before = examined.clone();
            as_before.related_tests[0].role = crate::domain::RelatedTestRole::Contributing;
            assert_eq!(
                witness.map(|w| w.fix_site.map(|site| site.test_name)),
                crate::domain::DiagnosticWitness::from_finding(&as_before)
                    .map(|w| w.fix_site.map(|site| site.test_name))
            );
            // An assertion ripr read keeps its strength miss.
            let mut weak = finding_for(class.clone(), &related);
            weak.related_tests[0].miss = Some(RelatedTestMiss::WeakAssertion);
            assert!(withhold_call_budget_gap(&mut weak, &index));
            assert_eq!(
                weak.related_tests[0].miss,
                Some(RelatedTestMiss::WeakAssertion)
            );
        }
        // A positive, an absent path and a producer-named limit are left
        // alone: a dropped call never turns them into a gap.
        for class in [ExposureClass::Exposed, ExposureClass::NoStaticPath] {
            let mut finding = finding_for(class.clone(), &related);
            assert!(!withhold_call_budget_gap(&mut finding, &index));
            assert_eq!(finding.class, class);
            assert_eq!(finding.static_limit_kind, None);
        }
        let mut named = finding_for(ExposureClass::ReachableUnrevealed, &related);
        named.static_limit_kind = Some(StaticLimitKind::RustMacroReachUnresolved);
        assert!(!withhold_call_budget_gap(&mut named, &index));
        assert_eq!(named.class, ExposureClass::ReachableUnrevealed);

        // A finding whose related test is a different test is untouched.
        let mut elsewhere = related.clone();
        elsewhere.name = "other".to_string();
        let mut finding = finding_for(ExposureClass::ReachableUnrevealed, &elsewhere);
        assert!(!withhold_call_budget_gap(&mut finding, &index));
        assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    }

    // The classifier's marker covers a saturated test the render cap
    // trimmed from the rows; it is consumed either way.
    let mut capped = marked();
    capped.evidence = vec![CALL_BUDGET_SATURATED.to_string()];
    capped.related_tests = Vec::new();
    assert!(withhold_call_budget_gap(&mut capped, &under));
    assert_eq!(capped.class, ExposureClass::StaticUnknown);
    assert!(!capped.evidence.iter().any(|l| l == CALL_BUDGET_SATURATED));
    let mut exposed = marked();
    exposed.class = ExposureClass::Exposed;
    exposed.evidence = vec![CALL_BUDGET_SATURATED.to_string()];
    assert!(!withhold_call_budget_gap(&mut exposed, &under));
    assert!(!exposed.evidence.iter().any(|l| l == CALL_BUDGET_SATURATED));
}
