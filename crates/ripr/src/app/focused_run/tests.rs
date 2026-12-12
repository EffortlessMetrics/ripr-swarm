use super::*;

/// #14079: status reads a retained record back as the counts the finish
/// recorded, and reads a record of another attempt, another kind, or
/// without parseable counts as absent.
#[test]
fn a_retained_record_reads_back_only_for_its_own_attempt_and_kind() -> Result<(), String> {
    let record = FocusedRunRecord {
        schema_version: FOCUSED_RUN_SCHEMA_VERSION,
        kind: FOCUSED_RUN_RECORD_KIND,
        attempt_id: "attempt-1".to_string(),
        head: "abc123".to_string(),
        file: "tests/math.rs".to_string(),
        module: None,
        ran_tests: vec!["adds".to_string(), "subtracts".to_string()],
        passed: 1,
        failed: 1,
        uncounted_ran: 3,
        edited_test: "covered",
        #[cfg(feature = "lang-go")]
        go: None,
        claim: "caller-supplied",
    };
    let text = String::from_utf8(record.render()?).map_err(|error| error.to_string())?;
    let reading = read_retained_focused_run(&text, "attempt-1");
    assert_eq!(reading, Some(record.reported()));
    let reading = reading.ok_or("the record did not read back")?;
    assert_eq!(
        (
            reading.file.as_str(),
            reading.ran,
            reading.passed,
            reading.failed
        ),
        ("tests/math.rs", 2, 1, 1)
    );
    assert_eq!(read_retained_focused_run(&text, "attempt-2"), None);
    assert_eq!(
        read_retained_focused_run(
            &text.replace(FOCUSED_RUN_RECORD_KIND, FOCUSED_RUN_INPUT_KIND),
            "attempt-1"
        ),
        None
    );
    assert_eq!(
        read_retained_focused_run(
            &text.replace("\"failed\": 1", "\"failed\": \"1\""),
            "attempt-1"
        ),
        None
    );
    assert_eq!(read_retained_focused_run("not json", "attempt-1"), None);
    Ok(())
}

const SOURCE: &str = "#[test]\nfn adds() {}\n\n#[test]\nfn subtracts() {}\n\nfn helper() {}\n";

fn scope<'a>(inline_module: Option<&'a str>) -> FocusedRunScope<'a> {
    FocusedRunScope {
        attempt_id: "attempt-1",
        head: "abc123",
        file: "tests/math.rs",
        file_source: SOURCE,
        inline_module,
        baseline_source: None,
        #[cfg(feature = "lang-go")]
        go: None,
    }
}

fn document(attempt: &str, head: &str, file: &str, events: Value) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "schema_version": "0.1",
        "kind": "focused_test_result",
        "attempt_id": attempt,
        "head": head,
        "test_file": file,
        "libtest_events": events,
    }))
    .unwrap_or_default()
}

fn refusal(raw: &[u8], scope: &FocusedRunScope) -> String {
    match validate_focused_run(raw, scope) {
        Ok(record) => format!("unexpectedly accepted: {record:?}"),
        Err(error) => error,
    }
}

fn ok(name: &str) -> Value {
    serde_json::json!({"type": "test", "event": "ok", "name": name})
}

#[test]
fn a_ran_test_defined_in_the_file_is_counted() {
    let raw = document(
        "attempt-1",
        "abc123",
        "tests/math.rs",
        serde_json::json!([ok("adds")]),
    );
    let record = validate_focused_run(&raw, &scope(None));
    assert_eq!(
        record.as_ref().map(FocusedRunRecord::counted),
        Ok(1),
        "{record:?}"
    );
}

/// #16311: the coverage reading attributes ran tests the way the gate
/// counted them, so a `[[test]]` target declared outside `tests/` reads
/// `covered` or `not_covered` rather than `unknown`.
#[test]
fn a_declared_target_outside_tests_reads_its_edited_test_coverage() {
    let before = "#[test]\nfn adds() {}\n\nfn helper() {}\n";
    let declared = FocusedRunScope {
        file: "spec/math.rs",
        baseline_source: Some(before),
        ..scope(None)
    };
    let reading = |name: &str| {
        let raw = document(
            "attempt-1",
            "abc123",
            "spec/math.rs",
            serde_json::json!([ok(name)]),
        );
        validate_focused_run(&raw, &declared).map(|record| record.edited_test)
    };
    assert_eq!(reading("subtracts"), Ok("covered"));
    assert_eq!(reading("adds"), Ok("not_covered"));
}

#[test]
fn zero_in_scope_tests_are_not_counted() {
    let events = serde_json::json!([
        {"type": "test", "event": "started", "name": "adds"},
        {"type": "test", "event": "ignored", "name": "subtracts"},
        ok("elsewhere"),
        ok("helper"),
    ]);
    let raw = document("attempt-1", "abc123", "tests/math.rs", events);
    let error = refusal(&raw, &scope(None));
    assert!(error.contains("no test ran"), "{error}");
}

#[test]
fn duplicates_do_not_pad_the_count() {
    let raw = document(
        "attempt-1",
        "abc123",
        "tests/math.rs",
        serde_json::json!([ok("adds"), ok("adds"), ok("adds")]),
    );
    let record = validate_focused_run(&raw, &scope(None));
    assert_eq!(
        record.as_ref().map(FocusedRunRecord::counted),
        Ok(1),
        "{record:?}"
    );
}

#[test]
fn another_attempt_head_file_or_shape_is_refused() {
    let events = serde_json::json!([ok("adds")]);
    for (raw, needle) in [
        (
            document("other", "abc123", "tests/math.rs", events.clone()),
            "bound to attempt",
        ),
        (
            document("attempt-1", "def456", "tests/math.rs", events.clone()),
            "bound to HEAD",
        ),
        (
            document("attempt-1", "abc123", "tests/other.rs", events.clone()),
            "selected test file",
        ),
        (b"not json".to_vec(), "not a valid"),
        (
            br#"{"schema_version":"0.1","kind":"focused_test_result"}"#.to_vec(),
            "not a valid",
        ),
        (
            document(
                "attempt-1",
                "abc123",
                "tests/math.rs",
                serde_json::json!([42]),
            ),
            "not a JSON object",
        ),
        (
            document(
                "attempt-1",
                "abc123",
                "tests/math.rs",
                serde_json::json!([{"type": "test", "event": "maybe", "name": "adds"}]),
            ),
            "unknown test event",
        ),
    ] {
        let error = refusal(&raw, &scope(None));
        assert!(error.contains(needle), "{needle}: {error}");
    }
}

#[test]
fn an_inline_module_counts_only_tests_through_that_module() {
    let source =
        "fn production() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n";
    let inline = FocusedRunScope {
        attempt_id: "attempt-1",
        head: "abc123",
        file: "src/lib.rs",
        file_source: source,
        inline_module: Some("tests"),
        ..scope(None)
    };
    let counted = document(
        "attempt-1",
        "abc123",
        "src/lib.rs",
        serde_json::json!([ok("tests::adds")]),
    );
    let record = validate_focused_run(&counted, &inline);
    assert_eq!(
        record.as_ref().map(FocusedRunRecord::counted),
        Ok(1),
        "{record:?}"
    );
    let wrong_module = document(
        "attempt-1",
        "abc123",
        "src/lib.rs",
        serde_json::json!([ok("other::adds"), ok("adds")]),
    );
    let error = refusal(&wrong_module, &inline);
    assert!(error.contains("no test ran"), "{error}");
}

#[test]
fn inline_result_requires_the_named_test_to_be_in_the_governed_module() {
    let source = "#[test] fn outside() {}\n#[cfg(test)] mod tests { #[test] fn inside() {} mod nested { #[test] fn deeper() {} } }\n";
    let inline = FocusedRunScope {
        attempt_id: "attempt-1",
        head: "abc123",
        file: "src/lib.rs",
        file_source: source,
        inline_module: Some("tests"),
        ..scope(None)
    };
    for name in [
        "tests::outside",
        "tests::nested::inside",
        "tests::inside::deeper",
    ] {
        let raw = document(
            "attempt-1",
            "abc123",
            "src/lib.rs",
            serde_json::json!([ok(name)]),
        );
        assert!(refusal(&raw, &inline).contains("no test ran"), "{name}");
    }
    for name in ["tests::inside", "tests::nested::deeper"] {
        let raw = document(
            "attempt-1",
            "abc123",
            "src/lib.rs",
            serde_json::json!([ok(name)]),
        );
        assert_eq!(
            validate_focused_run(&raw, &inline).map(|r| r.counted()),
            Ok(1),
            "{name}"
        );
    }
}

fn inline_counted(file: &str, name: &str) -> Result<usize, String> {
    let source =
        "fn production() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n";
    let inline = FocusedRunScope {
        attempt_id: "attempt-1",
        head: "abc123",
        file,
        file_source: source,
        inline_module: Some("tests"),
        ..scope(None)
    };
    let raw = document("attempt-1", "abc123", file, serde_json::json!([ok(name)]));
    validate_focused_run(&raw, &inline).map(|record| record.counted())
}

#[test]
fn an_inline_module_is_attributed_through_the_files_own_module_path() {
    for (file, name) in [
        ("src/foo.rs", "foo::tests::adds"),
        ("src/a/b.rs", "a::b::tests::adds"),
        ("src/a/mod.rs", "a::tests::adds"),
        ("src/lib.rs", "tests::adds"),
        ("src/main.rs", "tests::adds"),
        ("crates/x/src/foo.rs", "foo::tests::adds"),
        ("tests/it.rs", "tests::adds"),
    ] {
        assert_eq!(inline_counted(file, name), Ok(1), "{file} {name}");
    }
    // A same-named module in another file does not count.
    for (file, name) in [
        ("src/foo.rs", "bar::tests::adds"),
        ("src/foo.rs", "tests::adds"),
        ("src/a/b.rs", "a::tests::adds"),
        ("src/lib.rs", "foo::tests::adds"),
    ] {
        let error = inline_counted(file, name).err().unwrap_or_default();
        assert!(error.contains("no test ran"), "{file} {name}: {error}");
    }
}

#[test]
fn an_inline_module_whose_path_cannot_be_derived_counts_nothing() {
    for file in [
        "src/bin/tool.rs",
        "build.rs",
        "examples/demo.rs",
        "tests/common/mod.rs",
    ] {
        let error = inline_counted(file, "tests::adds")
            .err()
            .unwrap_or_default();
        assert!(error.contains("no test ran"), "{file}: {error}");
    }
}

#[test]
fn a_timeout_event_is_not_terminal_and_never_counts_by_itself() {
    let timeout = serde_json::json!({"type": "test", "event": "timeout", "name": "adds"});
    let raw = document(
        "attempt-1",
        "abc123",
        "tests/math.rs",
        serde_json::json!([timeout.clone(), ok("adds")]),
    );
    let record = validate_focused_run(&raw, &scope(None));
    assert_eq!(
        record.as_ref().map(FocusedRunRecord::counted),
        Ok(1),
        "{record:?}"
    );
    let alone = document(
        "attempt-1",
        "abc123",
        "tests/math.rs",
        serde_json::json!([timeout]),
    );
    let error = refusal(&alone, &scope(None));
    assert!(error.contains("no test ran"), "{error}");
}

#[test]
fn a_failure_the_file_does_not_explain_is_refused() {
    let foreign = document(
        "attempt-1",
        "abc123",
        "tests/math.rs",
        serde_json::json!([
            ok("adds"),
            {"type": "test", "event": "failed", "name": "elsewhere_breaks"}
        ]),
    );
    let error = refusal(&foreign, &scope(None));
    assert!(
        error.contains("not defined in `tests/math.rs`") && error.contains("elsewhere_breaks"),
        "{error}"
    );
    // An unattributed `ok` still never blocks (it simply is not counted).
    let foreign_ok = document(
        "attempt-1",
        "abc123",
        "tests/math.rs",
        serde_json::json!([ok("adds"), ok("elsewhere_fine")]),
    );
    let record = validate_focused_run(&foreign_ok, &scope(None));
    assert_eq!(
        record.as_ref().map(FocusedRunRecord::counted),
        Ok(1),
        "{record:?}"
    );
}

#[test]
fn the_finish_gate_needs_a_counted_passing_run() {
    let ran = |events: Value| {
        validate_focused_run(
            &document("attempt-1", "abc123", "tests/math.rs", events),
            &scope(None),
        )
    };
    let passing = ran(serde_json::json!([ok("adds")]));
    assert!(
        passing
            .as_ref()
            .is_ok_and(|r| require_passing_run(Some(r), "attempt-1", None).is_ok()),
        "{passing:?}"
    );
    let failing = ran(serde_json::json!([
        ok("adds"),
        {"type": "test", "event": "failed", "name": "subtracts"}
    ]));
    let failing = failing.as_ref().map_err(String::clone);
    let verdict = failing.map(|r| require_passing_run(Some(r), "attempt-1", None));
    assert!(
        verdict
            .as_ref()
            .is_ok_and(|v| v.as_ref().err().is_some_and(|e| e.contains("1 failed"))),
        "{verdict:?}"
    );
    let missing = require_passing_run(None, "attempt-1", None)
        .err()
        .unwrap_or_default();
    assert!(missing.contains("needs a focused test result"), "{missing}");
    let baseline = ProposalBaseline {
        file_prefix: Some(String::new()),
        tests: ["adds".to_string()].into(),
    };
    let old_only = ran(serde_json::json!([ok("adds")]));
    let old_only = old_only.as_ref().map_err(String::clone);
    let verdict = old_only.map(|r| require_passing_run(Some(r), "attempt-1", Some(&baseline)));
    assert!(
        verdict.as_ref().is_ok_and(|v| v
            .as_ref()
            .err()
            .is_some_and(|e| e.contains("already existed"))),
        "{verdict:?}"
    );
    let with_new = ran(serde_json::json!([ok("adds"), ok("subtracts")]));
    assert!(
        with_new
            .as_ref()
            .is_ok_and(|r| { require_passing_run(Some(r), "attempt-1", Some(&baseline)).is_ok() }),
        "{with_new:?}"
    );
}

#[test]
fn a_legacy_pending_claim_matches_only_without_the_derived_reading() {
    let legacy = "{\n  \"attempt_id\": \"a\",\n  \"passed\": 1,\n  \"failed\": 0\n}\n";
    let current = "{\n  \"attempt_id\": \"a\",\n  \"passed\": 1,\n  \"failed\": 0,\n  \"edited_test\": \"covered\"\n}\n";
    let changed = "{\n  \"attempt_id\": \"a\",\n  \"passed\": 0,\n  \"failed\": 1,\n  \"edited_test\": \"covered\"\n}\n";
    let other = "{\n  \"attempt_id\": \"a\",\n  \"passed\": 1,\n  \"failed\": 0,\n  \"edited_test\": \"unknown\"\n}\n";
    assert!(same_focused_claim(current, current));
    // A pre-#16311 pending record: only the derived reading may differ.
    assert!(same_focused_claim(current, legacy));
    assert!(!same_focused_claim(changed, legacy));
    // A current pending record keeps the exact byte comparison.
    assert!(!same_focused_claim(other, current));
    assert!(!same_focused_claim("not json", legacy));
}

#[test]
fn the_new_test_check_compares_file_internal_paths_exactly() {
    let before = "fn production() {}\n\n#[test]\nfn existing_discount() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn old() {}\n}\n";
    let check = |file: &str, names: &[&str]| {
        let baseline = baseline_test_names(file, before)?;
        let ran: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        require_new_test(&ran, "attempt-1", Some(&baseline))
    };
    let refused = |result: Result<(), String>| {
        result
            .err()
            .is_some_and(|error| error.contains("already existed"))
    };
    let in_math = baseline_test_names("src/math.rs", before);
    assert_eq!(
        in_math
            .as_ref()
            .map(|b| (b.file_prefix.clone(), b.tests.clone())),
        Ok((
            Some("math".to_string()),
            ["existing_discount".to_string(), "tests::old".to_string()].into()
        )),
        "{in_math:?}"
    );
    // A governed `tests::existing_discount` is new even though a
    // top-level `existing_discount` already existed.
    assert_eq!(
        check("src/math.rs", &["math::tests::existing_discount"]),
        Ok(())
    );
    assert!(refused(check("src/math.rs", &["math::tests::old"])));
    assert_eq!(
        check("src/math.rs", &["math::tests::old", "math::tests::added"]),
        Ok(())
    );
    // A name without the file's module path is not credited.
    assert!(refused(check("src/math.rs", &["tests::added"])));
    assert!(refused(check("src/math.rs", &["other::tests::added"])));
    // A crate root contributes no prefix.
    assert_eq!(check("src/lib.rs", &["tests::existing_discount"]), Ok(()));
    assert!(refused(check("src/lib.rs", &["tests::old"])));
    assert!(refused(check("src/lib.rs", &["existing_discount"])));
    // A file whose module path cannot be derived credits nothing.
    assert!(refused(check("src/bin/tool.rs", &["tests::added"])));
}

#[test]
fn a_non_rust_selected_file_is_refused_up_front() {
    let raw = document(
        "attempt-1",
        "abc123",
        "tests/test_math.py",
        serde_json::json!([ok("test_adds")]),
    );
    let python = FocusedRunScope {
        file: "tests/test_math.py",
        ..scope(None)
    };
    let error = refusal(&raw, &python);
    assert!(error.contains("Rust test files only"), "{error}");
}
