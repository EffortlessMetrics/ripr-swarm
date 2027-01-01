#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

#[test]
fn stub_detail_lines_escape_repository_controls() {
    let stub = crate::analysis::test_stub::RustTestStub {
        placement: TestStubPlacement::NewIntegrationFile {
            file: std::path::PathBuf::from("tests/t.rs"),
        },
        test_name: "t".to_string(),
        text: String::new(),
        already_present: false,
        fill_ins: vec!["expected \u{1b}[2J value".to_string()],
        derived_inputs: vec!["x = \"a\u{202e}b\"".to_string()],
        receiver_setup: Some(
            "subject = Bucket::new(\"\u{1b}]0;owned\u{7}\"), as in the existing test `t`"
                .to_string(),
        ),
        input_setup: Some("s = \"\u{1b}[2J\", as in the existing test `t`".to_string()),
        replaced_condition: None,
    };
    let lines = stub_detail_lines(&stub);
    assert_eq!(
        lines,
        vec![
            "Inputs from the changed code: x = \"a\\u{202e}b\"".to_string(),
            "Other inputs: s = \"\\u{1b}[2J\", as in the existing test `t`".to_string(),
            "Receiver: subject = Bucket::new(\"\\u{1b}]0;owned\\u{07}\"), as in the existing test `t`"
                .to_string(),
            "Fill in: expected \\u{1b}[2J value".to_string(),
        ]
    );
    assert!(lines.iter().all(|line| !line.chars().any(char::is_control)));
}

#[test]
fn human_refusal_carries_the_at_substitution_note() {
    let plain = refusal_message(
        "seam:1",
        "observer_required",
        "needs an observer",
        [&None, &None],
    );
    assert_eq!(
        plain,
        "agent stub: no test stub for seam seam:1 (observer_required): needs an observer"
    );
    let note = Some("note: src/lib.rs:8 has no stubbable gap".to_string());
    let noted = refusal_message(
        "seam:1",
        "observer_required",
        "needs an observer",
        [&note, &None],
    );
    assert_eq!(
        noted,
        "agent stub: no test stub for seam seam:1 (observer_required): needs an observer. note: src/lib.rs:8 has no stubbable gap"
    );
}

/// #7390: the not-found refusal — the most common agent-stub refusal, a
/// stale or mistyped seam id — must render the same versioned
/// `rust_test_stub` `state: "refused"` envelope the post-resolution
/// refusals emit, so an `--json` consumer can branch on the typed
/// `refusal.kind` instead of meeting free prose.
#[test]
fn not_found_refusal_renders_the_typed_envelope() -> Result<(), String> {
    let rendered = render_selector_refusal_document(
        &TestStubSelector::SeamId("no-such-seam".to_string()),
        "seam_not_found",
        "seam_id no-such-seam was not found",
    )
    .map_err(|error| format!("envelope render refused: {error:?}"))?;
    let document: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|error| format!("envelope was not parseable JSON: {error}"))?;
    assert_eq!(document["schema_version"], "0.5");
    assert_eq!(document["kind"], "rust_test_stub");
    assert_eq!(document["seam_id"], "no-such-seam");
    assert_eq!(document["state"], "refused");
    assert_eq!(document["refusal"]["kind"], "seam_not_found");
    assert_eq!(
        document["refusal"]["reason"],
        "seam_id no-such-seam was not found"
    );
    assert_eq!(document["warnings"], serde_json::json!([]));
    Ok(())
}

/// The ready document's `next_repair` block (#8727): the repair start
/// command, the packet's admitted edit surface, and — when the two
/// independent placements disagree — both files named.
#[test]
fn next_repair_block_carries_the_start_command_and_surface() -> Result<(), String> {
    let agreement = StubNextRepair {
        start_command: "ripr agent repair --root . --seam-id 8f7fa8644fd12280 --phase before"
            .to_string(),
        allowed_edit_surface: "tests/clamp_tests.rs".to_string(),
        placement_divergence: None,
    };
    let value = next_repair_json(&agreement, &[]);
    assert_eq!(
        value["start_command"],
        "ripr agent repair --root . --seam-id 8f7fa8644fd12280 --phase before"
    );
    assert_eq!(value["allowed_edit_surface"], "tests/clamp_tests.rs");
    assert!(
        value.get("placement_divergence").is_none(),
        "agreeing placements must omit the divergence key entirely: {value}"
    );

    let divergent = StubNextRepair {
        placement_divergence: Some(StubPlacementDivergence {
            stub_file: "src/clamp.rs".to_string(),
            packet_file: "tests/clamp_tests.rs".to_string(),
        }),
        ..agreement
    };
    let value = next_repair_json(&divergent, &[]);
    assert_eq!(value["placement_divergence"]["stub_file"], "src/clamp.rs");
    assert_eq!(
        value["placement_divergence"]["packet_file"],
        "tests/clamp_tests.rs"
    );
    Ok(())
}

/// The divergence warning names both files and states the consequence:
/// writing the stub where the stub says refuses the repair's before
/// phase, so the user can place the test in the admitted surface first.
#[test]
fn divergence_warning_names_both_files_and_the_consequence() {
    let divergence = StubPlacementDivergence {
        stub_file: "src/clamp.rs".to_string(),
        packet_file: "tests/clamp_tests.rs".to_string(),
    };
    let line = divergence_warning_line(&divergence);
    assert!(line.contains("src/clamp.rs"), "{line}");
    assert!(line.contains("tests/clamp_tests.rs"), "{line}");
    assert!(
        line.contains("before phase refuse"),
        "the warning must state the refusal consequence: {line}"
    );
}

/// #8727 review: `--write` with divergent placements is refused before
/// any file changes — the write would dirty a file outside the packet's
/// admitted surface and the advertised start command would meet the
/// before phase's dirty-premise refusal. The message names both files,
/// the consequence, and the supported route; an agreeing placement (or
/// no projected route) refuses nothing.
#[test]
fn divergent_write_refuses_before_writing_with_actionable_guidance() -> Result<(), String> {
    let agreeing = StubNextRepair {
        start_command: "ripr agent repair --root . --seam-id abc --phase before".to_string(),
        allowed_edit_surface: "tests/clamp_tests.rs".to_string(),
        placement_divergence: None,
    };
    if divergent_write_refusal("abc", &agreeing).is_some() {
        return Err("an agreeing placement must not refuse the write".to_string());
    }

    let divergent = StubNextRepair {
        placement_divergence: Some(StubPlacementDivergence {
            stub_file: "src/clamp.rs".to_string(),
            packet_file: "tests/clamp_tests.rs".to_string(),
        }),
        ..agreeing
    };
    let message = divergent_write_refusal("abc", &divergent)
        .ok_or_else(|| "a divergent placement must refuse the write".to_string())?;
    if !message.contains("src/clamp.rs") {
        return Err(format!("refusal must name the stub file: {message}"));
    }
    if !message.contains("tests/clamp_tests.rs") {
        return Err(format!("refusal must name the packet surface: {message}"));
    }
    if !message.contains("before phase would refuse") {
        return Err(format!(
            "refusal must state the dirty-premise consequence: {message}"
        ));
    }
    if !message.contains("No file was written") {
        return Err(format!("refusal must state nothing was written: {message}"));
    }
    if !message.contains("ripr agent repair --root . --seam-id abc --phase before") {
        return Err(format!(
            "refusal must name the supported repair start: {message}"
        ));
    }
    Ok(())
}

/// A location selector never resolved to a seam id, so the envelope
/// keeps the field set but leaves `seam_id` null rather than inventing
/// an identity.
#[test]
fn not_found_refusal_for_location_selector_keeps_seam_id_null() -> Result<(), String> {
    let rendered = render_selector_refusal_document(
        &TestStubSelector::At {
            file: "src/lib.rs".to_string(),
            line: 12,
            kind: None,
        },
        "seam_not_found",
        "no finding matched src/lib.rs:12",
    )
    .map_err(|error| format!("envelope render refused: {error:?}"))?;
    let document: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|error| format!("envelope was not parseable JSON: {error}"))?;
    assert_eq!(document["state"], "refused");
    assert_eq!(document["refusal"]["kind"], "seam_not_found");
    if !document["seam_id"].is_null() {
        return Err(format!(
            "a location selector must not invent a seam id: {document}"
        ));
    }
    Ok(())
}

/// #8891: on the stub path a strongly_gripped seam is exposed because its
/// tests already discriminate it. The default `Off` severity for the
/// class is the agent-brief rendering policy, not user configuration, so
/// the disclosure names the real reason instead of reusing the
/// packet/brief "configured off" wording.
#[test]
fn strongly_gripped_stub_names_the_real_reason() {
    let disclosure = stub_grip_disclosure(
        "clamp-seam",
        Some(SeamGripClass::StronglyGripped),
        &RiprConfig::default(),
    );
    assert_eq!(disclosure.grip_class, Some("strongly_gripped"));
    assert_eq!(disclosure.classification, Some("exposed"));
    assert_eq!(
        disclosure.warnings,
        vec![
            "seam clamp-seam is strongly_gripped: existing tests already discriminate it, so this stub is an optional scaffold for the location you named, not evidence of a missing discriminator"
                .to_string()
        ]
    );
    for warning in &disclosure.warnings {
        assert!(
            !warning.contains("configured off"),
            "nothing was configured off: {warning}"
        );
    }
}

/// A class a user severity actually disables keeps the packet
/// "configured off" wording on the stub path: there the config is the
/// real reason.
#[test]
fn config_disabled_class_stub_keeps_the_configured_off_wording() -> Result<(), String> {
    let config = crate::config::tests_only_parse(
        r#"
[severity.seams]
weakly_gripped = "off"
"#,
    )?;
    let disclosure =
        stub_grip_disclosure("clamp-seam", Some(SeamGripClass::WeaklyGripped), &config);
    assert_eq!(
        disclosure.warnings,
        vec![
            "seam clamp-seam is configured off for weakly_gripped seams and is not included in agent results"
                .to_string()
        ]
    );
    Ok(())
}

#[test]
fn open_gap_stub_has_no_omission_warning() {
    let disclosure = stub_grip_disclosure(
        "gap-seam",
        Some(SeamGripClass::Ungripped),
        &RiprConfig::default(),
    );
    assert_eq!(disclosure.grip_class, Some("ungripped"));
    assert_eq!(disclosure.classification, Some("no_static_path"));
    assert!(disclosure.warnings.is_empty(), "{:?}", disclosure.warnings);
}

#[test]
fn unknown_grip_stays_null_without_inventing_a_class() {
    let disclosure = stub_grip_disclosure("unknown-seam", None, &RiprConfig::default());
    assert_eq!(disclosure.grip_class, None);
    assert_eq!(disclosure.classification, None);
    assert!(disclosure.warnings.is_empty());
}

/// #6712: `.cargo/config.toml` redirects `TMPDIR` at `<workspace>/target`,
/// which is absent in a fresh worktree whose build output lives elsewhere.
fn scratch_crate(label: &str, source: &str) -> Result<std::path::PathBuf, String> {
    let parent = std::env::temp_dir();
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = parent.join(format!(
        "ripr-agent-stub-at-{label}-{}-{stamp}",
        std::process::id()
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

fn stub_at(root: &std::path::Path, at: &str, kind: &str) -> Result<(), CommandError> {
    let selector = TestStubSelector::parse_at(at)
        .and_then(|selector| selector.with_kind(kind))
        .map_err(CommandError::Failure)?;
    run_agent_stub(AgentStubOptions {
        root: root.to_path_buf(),
        root_explicit: true,
        selector,
        was: None,
        write: false,
        nearest: false,
        json: false,
    })
}

fn stub_write_at(root: &std::path::Path, at: &str, kind: &str) -> Result<(), CommandError> {
    let selector = TestStubSelector::parse_at(at)
        .and_then(|selector| selector.with_kind(kind))
        .map_err(CommandError::Failure)?;
    run_agent_stub(AgentStubOptions {
        root: root.to_path_buf(),
        root_explicit: true,
        selector,
        was: None,
        write: true,
        nearest: false,
        json: false,
    })
}

fn stub_nearest_at(root: &std::path::Path, at: &str, kind: &str) -> Result<(), CommandError> {
    let selector = TestStubSelector::parse_at(at)
        .and_then(|selector| selector.with_kind(kind))
        .map_err(CommandError::Failure)?;
    run_agent_stub(AgentStubOptions {
        root: root.to_path_buf(),
        root_explicit: true,
        selector,
        write: false,
        nearest: true,
        was: None,
        json: false,
    })
}

/// #8891: the second `--write` for the same seam recomputes the identical
/// test function. The command must leave the file alone (no `_2`
/// duplicate appended) and the resolution must flag the stub as already
/// present so the CLI reports "already written".
#[test]
fn second_write_for_the_same_seam_reports_already_written() -> Result<(), String> {
    const OPEN_GAP: &str =
        "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";
    let root = scratch_crate("rewrite-clarity", OPEN_GAP)?;
    stub_write_at(&root, "src/lib.rs:2", "predicate")
        .map_err(|error| format!("first write must succeed: {error:?}"))?;
    let written =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    if written.matches("fn clamp_to_boundary_test(").count() != 1 {
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!(
            "first write must add exactly one base-named stub:\n{written}"
        ));
    }

    // The recomputed stub for the same seam is byte-identical to the one
    // on disk, so the name collision is ripr's own earlier write, not a
    // genuinely different test: it must be flagged already present.
    let selector = TestStubSelector::parse_at("src/lib.rs:2")
        .and_then(|selector| selector.with_kind("predicate"))
        .map_err(|error| error.to_string())?;
    let resolution =
        crate::app::test_stub::resolve_test_stub(&root, &RiprConfig::default(), &selector)
            .map_err(|error| format!("{error:?}"))?;
    let already_present = resolution
        .outcome
        .as_ref()
        .map_err(|refusal| format!("the second lookup must stay ready: {refusal:?}"))?
        .already_present;

    // The CLI's second `--write` must stay a ready exit 0 and leave the
    // single base-named stub in place instead of suffixing a `_2`.
    let second = stub_write_at(&root, "src/lib.rs:2", "predicate");
    let rewritten =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    second.map_err(|error| format!("second write must stay ready: {error:?}"))?;
    assert!(
        already_present,
        "the byte-identical recompute must be detected as already present"
    );
    if rewritten.matches("fn clamp_to_boundary_test(").count() != 1 || rewritten.contains("_2(") {
        return Err(format!(
            "second write must not append a `_2` duplicate:\n{rewritten}"
        ));
    }
    Ok(())
}

/// #8361: a stub for an owner named `actual` binds `let actual =
/// actual(..)`. That local cannot take the donor test's call, so a second
/// `--write` must still copy the donor's input, recognize its own stub
/// and leave the file byte-identical.
#[test]
fn second_write_keeps_copied_inputs_when_the_owner_is_named_actual() -> Result<(), String> {
    const SOURCE: &str = "pub type Verdict = bool;\npub fn actual(amount: i64, rate: u32) -> Verdict {\n    if rate > 500 {\n        amount > 0\n    } else {\n        false\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn approves() {\n        assert!(actual(7, 900));\n    }\n}\n";
    let root = scratch_crate("rewrite-actual", SOURCE)?;
    stub_write_at(&root, "src/lib.rs:3", "predicate")
        .map_err(|error| format!("first write must succeed: {error:?}"))?;
    let first =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    let second = stub_write_at(&root, "src/lib.rs:3", "predicate");
    let rewritten =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    second.map_err(|error| format!("second write must stay ready: {error:?}"))?;
    if !first.contains("let amount: i64 = 7;") || !first.contains("let actual = actual(") {
        return Err(format!(
            "fixture: the first write must copy `amount` and bind `actual`:\n{first}"
        ));
    }
    if first.matches("fn actual_boundary_test").count() != 1 {
        return Err(format!("first write must add exactly one stub:\n{first}"));
    }
    if rewritten != first {
        return Err(format!(
            "second write must leave the file byte-identical:\n{rewritten}"
        ));
    }
    Ok(())
}

/// #8990 review X3: `already_present` is read before the CLI reports the
/// idempotent write. When the placement file changes after resolution so
/// the stub is gone, the revalidation hands back a fresh not-present
/// stub and the write proceeds; when nothing changed, the write stays a
/// no-op.
#[test]
fn already_present_write_revalidates_the_placement_file() -> Result<(), String> {
    const OPEN_GAP: &str =
        "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";
    let root = scratch_crate("rewrite-stale", OPEN_GAP)?;
    stub_write_at(&root, "src/lib.rs:2", "predicate")
        .map_err(|error| format!("first write must succeed: {error:?}"))?;
    let selector = TestStubSelector::parse_at("src/lib.rs:2")?.with_kind("predicate")?;
    // Resolve while the stub is on disk: already_present.
    let resolution =
        crate::app::test_stub::resolve_test_stub(&root, &RiprConfig::default(), &selector)
            .map_err(|error| format!("{error:?}"))?;
    let present = resolution
        .outcome
        .as_ref()
        .map_err(|refusal| format!("the stub on disk must resolve as ready: {refusal:?}"))?;
    if !present.already_present {
        let _ = std::fs::remove_dir_all(&root);
        return Err("fixture: the stub on disk must resolve as already present".to_string());
    }
    // Unchanged bytes: the skip survives the re-read.
    match revalidate_already_present_stub(&root, &RiprConfig::default(), &selector, None) {
        Ok(AlreadyPresentRevalidation::Current(_)) => {}
        other => {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!(
                "an unchanged placement file must revalidate as current: {other:?}"
            ));
        }
    }
    // A concurrent edit removes the stub after resolution: the
    // revalidation must not report success from the stale read; it
    // returns a fresh resolution whose stub writes through the guarded
    // path.
    std::fs::write(root.join("src/lib.rs"), OPEN_GAP).map_err(|error| error.to_string())?;
    let outcome = revalidate_already_present_stub(&root, &RiprConfig::default(), &selector, None);
    let AlreadyPresentRevalidation::Rewrite(fresh) = outcome.inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&root);
    })?
    else {
        let _ = std::fs::remove_dir_all(&root);
        return Err("a removed stub must not revalidate as current".to_string());
    };
    let stub = fresh.outcome.as_ref().map_err(|refusal| {
        let _ = std::fs::remove_dir_all(&root);
        format!("the fresh resolution must stay ready: {refusal:?}")
    })?;
    if stub.already_present {
        let _ = std::fs::remove_dir_all(&root);
        return Err("the fresh stub after removal must not flag already_present".to_string());
    }
    write_test_stub(&root, &fresh, stub).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&root);
    })?;
    let rewritten =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    if rewritten.matches("fn clamp_to_boundary_test(").count() != 1 {
        return Err(format!(
            "the rewritten stub must be back in the file:\n{rewritten}"
        ));
    }
    Ok(())
}

/// Same fixture as `at_kind_stub_discloses_a_strongly_gripped_inventory_class`
/// in `app/test_stub.rs`: the comparison on line 2 is already pinned. Line 3
/// is the function's closing brace, so `--at` substitutes. The #8364 test
/// covers `return_value` through `resolve_test_stub`; this one is the CLI
/// adapter and a different family (`predicate`).
const GRIPPED_PREDICATE: &str = "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn at_boundary_clamps() {\n        assert_eq!(clamp_to(100), 0);\n        assert_eq!(clamp_to(99), 99);\n        assert_eq!(clamp_to(500), 0);\n    }\n}\n";

const ASYNC_PREDICATE: &str =
    "pub async fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";

/// #8444 item 3: an off-line `--at` whose nearest gap is stubbable still
/// returns a ready stub through the CLI adapter, not a selector miss.
/// Rendered warning *order* is pinned by `crates/ripr/tests/agent_stub_at_disclosure.rs`
/// because this command writes the note with `println!`.
#[test]
fn off_line_predicate_at_on_a_gripped_gap_stays_ready() -> Result<(), String> {
    let root = scratch_crate("gripped-predicate", GRIPPED_PREDICATE)?;
    let refused = stub_at(&root, "src/lib.rs:3", "predicate");
    let result = stub_nearest_at(&root, "src/lib.rs:3", "predicate");
    let _ = std::fs::remove_dir_all(&root);
    let Err(CommandError::Decision(message)) = refused else {
        return Err(format!("off-line --at must refuse, got {refused:?}"));
    };
    if !message.contains("no_gap_at_line") {
        return Err(format!("refusal must be typed: {message}"));
    }
    result.map_err(|error| format!("--nearest must stub the nearest predicate: {error}"))
}

/// #8444 item 3: an off-line `--at` whose nearest gap then refuses is a
/// post-resolution refusal for that seam, not `seam_not_found`. The
/// substitution note is not in this `Decision` string (human stdout stays
/// empty on refusal); the JSON envelope pin lives in
/// `crates/ripr/tests/agent_stub_at_disclosure.rs`.
#[test]
fn off_line_at_that_ends_in_a_refusal_names_the_nearest_seam() -> Result<(), String> {
    let root = scratch_crate("async-predicate", ASYNC_PREDICATE)?;
    let result = stub_nearest_at(&root, "src/lib.rs:3", "predicate");
    let _ = std::fs::remove_dir_all(&root);
    let Err(CommandError::Decision(message)) = result else {
        return Err(format!(
            "substituted async owner must be a post-resolution refusal, got {result:?}"
        ));
    };
    if !message.contains("no test stub for seam") || !message.contains("owner_async") {
        return Err(format!(
            "refusal must name the nearest seam's producer reason, got {message}"
        ));
    }
    if message.contains("no predicate seam ripr can stub is in the function") {
        return Err(format!(
            "off-line --at must not fall through to a selector miss: {message}"
        ));
    }
    Ok(())
}

/// #11978: a stub present at first resolution is revalidated before `--write`;
/// a fresh resolution for another line is refused like the first would be.
#[test]
fn revalidation_cannot_bypass_the_off_target_refusal() -> Result<(), String> {
    const OPEN_GAP: &str =
        "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";
    let root = scratch_crate("revalidate-gate", OPEN_GAP)?;
    stub_write_at(&root, "src/lib.rs:2", "predicate")
        .map_err(|error| format!("first write must succeed: {error:?}"))?;
    let resolve = |at: &str| {
        let selector = TestStubSelector::parse_at(at).and_then(|s| s.with_kind("predicate"))?;
        crate::app::test_stub::resolve_test_stub(&root, &RiprConfig::default(), &selector)
            .map(|resolution| (selector, resolution))
            .map_err(|error| format!("{error:?}"))
    };
    let (selector, moved) = resolve("src/lib.rs:3")?;
    let (_, present) = resolve("src/lib.rs:2")?;
    assert!(moved.at_off_target);
    assert!(present.outcome.as_ref().is_ok_and(|s| s.already_present));
    let options = AgentStubOptions {
        root: root.clone(),
        root_explicit: true,
        selector,
        write: true,
        nearest: false,
        was: None,
        json: false,
    };
    let result = revalidate_then_gate(&options, present, || {
        Ok(AlreadyPresentRevalidation::Rewrite(Box::new(moved)))
    });
    let _ = std::fs::remove_dir_all(&root);
    match result {
        Err(CommandError::Decision(message)) if message.contains("no_gap_at_line") => Ok(()),
        other => Err(format!(
            "expected no_gap_at_line, got {:?}",
            other.map(|(resolution, _)| resolution.seam_line)
        )),
    }
}
