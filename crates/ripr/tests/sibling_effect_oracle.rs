//! #7794: sibling parser assertions cannot observe an aggregation effect.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_SCRATCH: AtomicUsize = AtomicUsize::new(0);

trait CheckedFixtureReplace {
    fn replace_checked(&self, from: &str, to: &str) -> String;
}

impl CheckedFixtureReplace for str {
    fn replace_checked(&self, from: &str, to: &str) -> String {
        let replaced = str::replace(self, from, to);
        assert_ne!(
            replaced, self,
            "fixture replacement `{from}` matched no source text"
        );
        replaced
    }
}

#[test]
#[should_panic(expected = "fixture replacement `missing pattern` matched no source text")]
fn fixture_replacement_rejects_missing_pattern() {
    let _ = "fixture source".replace_checked("missing pattern", "replacement");
}

const SOURCE: &str =
    include_str!("../../../fixtures/rust_sibling_effect_oracle/input/src/sensors/ripr_limits.rs");
const DIFF: &str = include_str!("../../../fixtures/rust_sibling_effect_oracle/diff.patch");

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn effect(source: &str, diff: &str, expression: &str) -> Result<Value, String> {
    finding(source, diff, expression, "side_effect")
}

fn finding(source: &str, diff: &str, expression: &str, family: &str) -> Result<Value, String> {
    finding_with_files(source, diff, expression, family, &[])
}

fn finding_with_files(
    source: &str,
    diff: &str,
    expression: &str,
    family: &str,
    extra_files: &[(&str, &str)],
) -> Result<Value, String> {
    finding_with_files_in(Mode::Draft, source, diff, expression, family, extra_files)
}

fn finding_with_files_in(
    mode: Mode,
    source: &str,
    diff: &str,
    expression: &str,
    family: &str,
    extra_files: &[(&str, &str)],
) -> Result<Value, String> {
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-sibling-effect-{}-{}",
        std::process::id(),
        NEXT_SCRATCH.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(scratch.0.join("src/sensors")).map_err(|e| e.to_string())?;
    std::fs::write(
        scratch.0.join("Cargo.toml"),
        "[package]\nname=\"sibling_effect\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), "mod sensors;\n").map_err(|e| e.to_string())?;
    std::fs::write(scratch.0.join("src/sensors/mod.rs"), "mod ripr_limits;\n")
        .map_err(|e| e.to_string())?;
    std::fs::write(scratch.0.join("src/sensors/ripr_limits.rs"), source)
        .map_err(|e| e.to_string())?;
    for (relative, contents) in extra_files {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, contents).map_err(|e| e.to_string())?;
    }
    let patch = scratch.0.join("change.diff");
    std::fs::write(&patch, diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(patch),
        mode,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|e| e.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|f| f["probe"]["expression"] == expression && f["probe"]["family"] == family)
        .cloned()
        .ok_or_else(|| format!("missing effect: {json}"))
}

#[test]
fn parser_only_decoys_cannot_supply_aggregation_discrimination() -> Result<(), String> {
    // The retained `json!(format!(..))` at line 101 nests a macro inside
    // `json!`, which execution admission (#8927, RIPR-SPEC-0197 MacroArgument)
    // refuses file-wide, so on the verbatim file every assertion is refused and
    // `with == control` would prove nothing about the decoys. Bind the value
    // first on the same line (line numbers unchanged) so the real assertions are
    // admitted and the decoy comparison is discriminating again.
    let source = SOURCE.replace_checked(
        "json!(format!(\"{:x}\", Sha256::digest(&bytes)))",
        "{ let hex = format!(\"{:x}\", Sha256::digest(&bytes)); json!(hex) }",
    );
    let source = source.as_str();
    let with = effect(source, DIFF, ".or_default()")?;
    let without = source.replace_checked("assert_eq!(parse_note(&oriented), expected);", "let _ = parse_note(&oriented);").replace_checked("assert_eq!(\n            parse_note(&format!(\"{oriented} {MODULE_AMBIGUOUS_PARENT_NEXT_STEP}\")),\n            expected\n        );", "let _ = parse_note(&format!(\"{oriented} {MODULE_AMBIGUOUS_PARENT_NEXT_STEP}\"));");
    assert_ne!(without, source);
    assert!(!without.contains("assert_eq!(parse_note(&oriented), expected);"));
    assert!(!without.contains("parse_note(&format!(\"{oriented} {MODULE_AMBIGUOUS_PARENT_NEXT_STEP}\")),\n            expected"));
    assert!(without.contains("parse_note(&oriented)"));
    assert!(
        without
            .contains("parse_note(&format!(\"{oriented} {MODULE_AMBIGUOUS_PARENT_NEXT_STEP}\"))")
    );
    let without = without.replace_checked(
        "let expected =",
        "let expected: Option<Vec<(String, String)>> =",
    );
    // The decoy test's `for malformed in [format!(..), ..]` loop runs its
    // smoke assertion (#14116, non-empty array loops), which would lift the
    // control on its own; drop it too so the control keeps no admitted
    // assertion.
    let without = without.replace_checked(
        "assert!(parse_note(&malformed).is_none(), \"{malformed}\");",
        "let _ = parse_note(&malformed);",
    );
    let control = effect(&without, DIFF, ".or_default()")?;
    let rows = with["related_tests"]
        .as_array()
        .ok_or("missing related tests")?;
    let decoys: Vec<_> = rows
        .iter()
        .filter(|r| r["name"] == "module_note_orientation_sentence_accepts_optional_next_step")
        .collect();
    assert_eq!(decoys.len(), 2, "{with}");
    // #17469: the parser-only decoys never call the owner and reach it only
    // through unindexed std calls, so they keep their rows but supply no oracle.
    for row in decoys {
        assert_eq!(row["relation_reason"], "same_test_file", "{row}");
        assert_eq!(row["miss"], "no_call_path", "{row}");
    }
    for caller in [
        "module_note_line_byte_boundary_excludes_line_terminators",
        "module_evidence_retains_single_pass_duplicates_benign_and_unavailable",
    ] {
        assert!(
            rows.iter()
                .any(|r| r["name"] == caller && r["relation_reason"] == "direct_owner_call"),
            "missing real caller: {with}"
        );
        assert!(
            control["related_tests"]
                .as_array()
                .ok_or("missing control rows")?
                .iter()
                .any(|r| r["name"] == caller && r["relation_reason"] == "direct_owner_call"),
            "missing retained control caller: {control}"
        );
    }
    // #17469: with the decoys supplying no oracle, the finding equals the
    // control below; a credited decoy would lift it.
    assert_eq!(with["classification"], "reachable_unrevealed", "{with}");
    assert_eq!(with["ripr"]["discriminate"]["state"], "no", "{with}");
    // The control drops the two parser-only equalities. The retained callers'
    // own assertions stay refused (the `if`-branch aggregation assertion is not
    // admitted), so without the decoys nothing is admitted at all
    // (`reachable_unrevealed`, discriminate `no`). With them the finding may rise
    // only to the unconfirmed-observation floor above (`weakly_exposed`, `weak`):
    // a credited decoy would read `exposed`/`yes` and fail the assertions above.
    assert_eq!(
        control["classification"], "reachable_unrevealed",
        "{control}"
    );
    assert_eq!(control["ripr"]["discriminate"]["state"], "no", "{control}");
    Ok(())
}

/// The verbatim retained module nests `format!` inside `json!` (line 101).
/// Execution admission (#8927) refuses that file-wide, so the finding is
/// `reachable_unrevealed` with no credit for any assertion, decoy or real.
#[test]
fn nested_macro_argument_refuses_every_assertion_in_the_retained_module() -> Result<(), String> {
    let with = effect(SOURCE, DIFF, ".or_default()")?;
    assert_eq!(with["classification"], "reachable_unrevealed", "{with}");
    assert_eq!(with["ripr"]["discriminate"]["state"], "no", "{with}");
    let rows = with["related_tests"]
        .as_array()
        .ok_or("missing related tests")?;
    assert!(
        rows.iter().all(|r| {
            matches!(
                r["miss"].as_str(),
                Some("assertion_not_credited" | "assertion_inert" | "assertion_admission_unproven")
            )
        }),
        "{with}"
    );
    Ok(())
}

#[test]
fn direct_effect_observer_retains_strong_credit() -> Result<(), String> {
    let source = "use std::cell::RefCell;\nstruct Recorder { sent: RefCell<Vec<String>> }\nfn record(recorder: &Recorder, payload: &str) {\n    recorder.sent.borrow_mut().push(payload.to_owned());\n}\n#[test]\nfn observes() {\n    let recorder = Recorder { sent: RefCell::new(Vec::new()) };\n    record(&recorder, \"note\");\n    assert_eq!(*recorder.sent.borrow(), vec![\"note\".to_owned()]);\n}\n";
    let diff = "diff --git a/src/sensors/ripr_limits.rs b/src/sensors/ripr_limits.rs\n--- a/src/sensors/ripr_limits.rs\n+++ b/src/sensors/ripr_limits.rs\n@@ -3,3 +3,3 @@\n fn record(recorder: &Recorder, payload: &str) {\n-    recorder.sent.borrow_mut().push(\"old\".to_owned());\n+    recorder.sent.borrow_mut().push(payload.to_owned());\n }\n";
    for source in [
        source.to_string(),
        source.replace_checked("#[test]", "fn through_helper(recorder: &Recorder, payload: &str) { record(recorder, payload); }\n#[test]").replace_checked("record(&recorder, \"note\")", "through_helper(&recorder, \"note\")"),
    ] {
        for family in ["side_effect", "call_deletion"] {
        let finding = finding(&source, diff, "recorder.sent.borrow_mut().push(payload.to_owned())", family)?;
        // The strong oracle is kept on the row, but the #12010 identity gate
        // finds no sink identity for a recorder read through the argument
        // the owner writes, so the discriminator reads weak (#17712).
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
        assert_eq!(finding["ripr"]["discriminate"]["state"], "weak", "{finding}");
        assert_eq!(finding["related_tests"][0]["oracle_strength"], "strong", "{finding}");
        }
    }
    Ok(())
}

const ITERATOR_OBSERVER: &str = r#"use std::{cell::Cell, rc::Rc};
struct Counter { sink: Rc<Cell<usize>>, finished: bool }
impl Iterator for Counter {
    type Item = ();
    fn next(&mut self) -> Option<()> {
        if self.finished { return None; }
        self.finished = true;
        self.sink.set(1);
        Some(())
    }
}
#[derive(Debug, PartialEq)] struct Observation { cell: Rc<Cell<usize>> }
#[test]
fn direct_smoke() {
    let mut counter = Counter { sink: Rc::new(Cell::new(0)), finished: false };
    let _ = counter.next();
}
#[test]
fn implicit_observer() {
    let state = Rc::new(Cell::new(0));
    let counter = Counter { sink: state.clone(), finished: false };
    for _ in counter {}
    assert_eq!(Observation { cell: state }, Observation { cell: Rc::new(Cell::new(1)) });
}
"#;
const ADD_OBSERVER: &str = r#"use std::ops::Add;
use std::{cell::Cell, rc::Rc};
struct Counter { sink: Rc<Cell<usize>>, finished: bool }
impl std::ops::Add<()> for Counter {
    type Output = ();
    fn add(self, _: ()) {
        self.sink.set(1);
    }
}
#[derive(Debug, PartialEq)] struct Observation { cell: Rc<Cell<usize>> }
#[test]
fn direct_smoke() {
    let counter = Counter { sink: Rc::new(Cell::new(0)), finished: false };
    let _ = counter.add(());
}
#[test]
fn implicit_observer() {
    let state = Rc::new(Cell::new(0));
    let counter = Counter { sink: state.clone(), finished: false };
    let _ = counter + ();
    assert_eq!(Observation { cell: state }, Observation { cell: Rc::new(Cell::new(1)) });
}
"#;

fn changed_effect(source: &str, expression: &str) -> String {
    let line = source
        .lines()
        .position(|line| line.contains(expression))
        .unwrap_or(0)
        + 1;
    let previous = expression.replace_checked("(1)", "(0)");
    format!(
        "--- a/src/sensors/ripr_limits.rs\n+++ b/src/sensors/ripr_limits.rs\n@@ -{line},1 +{line},1 @@\n-        {previous};\n+        {expression};\n"
    )
}

#[test]
fn implicit_observer_distinguishes_an_unrelated_drop_from_receiver_cleanup() -> Result<(), String> {
    let expression = "self.sink.set(1)";
    let unrelated = "struct Marker; impl Drop for Marker { fn drop(&mut self) {} }";
    // The generated destructor writes the expected value even with the changed
    // call removed. The loop and assertion alone cannot distinguish the call.
    let cleanup = r#"
macro_rules! impl_cleanup {
    ($ty:ty) => { impl Drop for $ty { fn drop(&mut self) { self.sink.set(1); } } };
}
impl_cleanup!(super::Counter);
"#;
    for (suffix, classification, discrimination) in [
        ("", "exposed", "yes"),
        ("mod cleanup;", "weakly_exposed", "weak"),
        (unrelated, "weakly_exposed", "weak"),
    ] {
        let mut files = vec![
            ("src/sensors/mod.rs", "mod ripr_limits; mod bookkeeping;"),
            ("src/sensors/bookkeeping.rs", unrelated),
        ];
        if suffix == "mod cleanup;" {
            files.push(("src/sensors/ripr_limits/cleanup.rs", cleanup));
        }
        let source = format!("{ITERATOR_OBSERVER}\n{suffix}");
        let row = finding_with_files(
            &source,
            &changed_effect(&source, expression),
            expression,
            "call_deletion",
            &files,
        )?;
        assert_eq!(row["classification"], classification, "{row}");
        assert_eq!(
            row["ripr"]["discriminate"]["state"], discrimination,
            "{row}"
        );
        let observer = row["related_tests"]
            .as_array()
            .ok_or("missing related tests")?
            .iter()
            .find(|test| test["name"] == "implicit_observer")
            .ok_or("missing observer")?;
        assert_eq!(observer["miss"].is_null(), discrimination == "yes", "{row}");
    }
    Ok(())
}

/// #9407: a `macro_rules!` definition in an unrelated module, made visible by
/// `#[macro_use] mod`, no longer withholds implicit-observer credit, because
/// it expands only where it is invoked and every invocation is checked. An
/// invocation of it anywhere, nested in an allowlisted macro's arguments, or
/// a definition that shadows an allowlisted macro still refuses.
#[test]
fn an_unused_macro_definition_elsewhere_keeps_implicit_observer_credit() -> Result<(), String> {
    let expression = "self.sink.set(1)";
    let twice = "macro_rules! twice { ($e:expr) => { $e; $e } }\n";
    for (module, classification) in [
        (twice.to_string(), "exposed"),
        // Logical negation of a parenthesised operand is not a macro call.
        (
            "fn f() { assert!(!(1 > 2)); let _ = format!(\"{}\", !(true)); }\n".to_string(),
            "exposed",
        ),
        // A struct-field `:` is not a path separator.
        (
            "fn f() { assert_eq!(V { xs: vec![1] }, V { xs: vec![1] }); }\n".to_string(),
            "exposed",
        ),
        (
            format!("{twice}fn f() {{ twice!(1); }}\n"),
            "weakly_exposed",
        ),
        (
            format!("{twice}fn f() {{ assert!(twice!(true)); }}\n"),
            "weakly_exposed",
        ),
        (
            "macro_rules! vec { ($($t:tt)*) => { Vec::<u8>::new() } }\n".to_string(),
            "weakly_exposed",
        ),
    ] {
        let files = [
            ("src/lib.rs", "#[macro_use]\nmod macros;\nmod sensors;\n"),
            ("src/macros.rs", module.as_str()),
        ];
        let row = finding_with_files(
            ITERATOR_OBSERVER,
            &changed_effect(ITERATOR_OBSERVER, expression),
            expression,
            "call_deletion",
            &files,
        )?;
        assert_eq!(row["classification"], classification, "{module}: {row}");
    }
    Ok(())
}

#[test]
fn an_unindexed_macro_use_module_keeps_its_assertion_unadmitted() -> Result<(), String> {
    // Instant mode indexes the changed file and its module parents, not an
    // unchanged `#[macro_use]` child, whose definitions could shadow
    // `assert_eq!` unseen. Gap admission refuses the assertion there, so the
    // #9407 surface admission cannot credit it (CodeRabbit on #19491).
    let expression = "self.sink.set(1)";
    let diff = changed_effect(ITERATOR_OBSERVER, expression);
    let shadow = "macro_rules! twice { ($e:expr) => { $e; $e } }\n";
    let root = ("src/lib.rs", "#[macro_use]\nmod macros;\nmod sensors;\n");
    let files = [root, ("src/macros.rs", shadow)];
    let instant = finding_with_files_in(
        Mode::Instant,
        ITERATOR_OBSERVER,
        &diff,
        expression,
        "call_deletion",
        &files,
    )?;
    assert_eq!(instant["classification"], "static_unknown", "{instant}");
    assert_eq!(
        instant["related_tests"][1]["miss"], "assertion_admission_unproven",
        "{instant}"
    );
    let draft = finding_with_files(
        ITERATOR_OBSERVER,
        &diff,
        expression,
        "call_deletion",
        &files,
    )?;
    assert_eq!(draft["classification"], "exposed", "{draft}");
    let plain = finding_with_files_in(
        Mode::Instant,
        ITERATOR_OBSERVER,
        &diff,
        expression,
        "call_deletion",
        &[("src/lib.rs", "mod sensors;\n")],
    )?;
    assert_eq!(plain["classification"], "exposed", "{plain}");
    Ok(())
}

#[test]
fn implicit_trait_effect_observers_retain_strong_credit() -> Result<(), String> {
    for source in [
        ITERATOR_OBSERVER.to_string(),
        ITERATOR_OBSERVER.replace_checked("for _ in counter {}", "counter.for_each(|_| {});"),
        ITERATOR_OBSERVER
            .replace_checked(
                "let counter = Counter { sink: state.clone()",
                "let mut counter = Counter { sink: state.clone()",
            )
            .replace_checked("for _ in counter {}", "while counter.next().is_some() {}"),
        ADD_OBSERVER.to_string(),
    ] {
        let finding = finding(
            &source,
            &changed_effect(&source, "self.sink.set(1)"),
            "self.sink.set(1)",
            "call_deletion",
        )?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
        assert_eq!(finding["ripr"]["discriminate"]["state"], "yes", "{finding}");
        let rows = finding["related_tests"]
            .as_array()
            .ok_or("missing observer rows")?;
        assert!(rows.iter().any(|r| r["name"] == "direct_smoke" && r["relation_reason"] == "direct_owner_call"), "{finding}");
        assert!(
            rows.iter()
                .any(|r| r["name"] == "implicit_observer" && r["miss"].is_null()),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn free_and_inherent_trait_method_names_do_not_admit_decoys() -> Result<(), String> {
    for source in [
        ITERATOR_OBSERVER.replace_checked("impl Iterator for Counter {\n    type Item = ();", "impl Counter {"),
        ITERATOR_OBSERVER.replace_checked("impl Iterator for Counter {\n    type Item = ();\n    fn next(&mut self) -> Option<()> {", "fn next(counter: &mut Counter) -> Option<()> {").replace_checked("self.", "counter.").replace_checked("    }\n}\n#[derive", "}\n#[derive").replace_checked("counter.next()", "next(&mut counter)"),
    ] {
        for source in [source.clone(), format!("{source}\nstruct Other;\nimpl Iterator for Other {{ type Item = (); fn next(&mut self) -> Option<()> {{ None }} }}\n")] {
        let source = source.replace_checked("for _ in counter {}", "let _ = counter;").replace_checked("Cell::new(1)", "Cell::new(0)");
        let expression = if source.contains("self.sink.set(1)") { "self.sink.set(1)" } else { "counter.sink.set(1)" };
        let finding = finding(&source, &changed_effect(&source, expression), expression, "call_deletion")?;
        // #17469: an inherent or free `next` is reachable from the decoy's
        // implicit iteration only while some trait impl named `next` exists
        // (here `Other`'s); without one the decoy supplies no oracle at all.
        let (class, state, miss) = if source.contains("impl Iterator for Other") {
            ("weakly_exposed", "weak", "observation_unconfirmed")
        } else {
            ("reachable_unrevealed", "no", "no_call_path")
        };
        assert_eq!(finding["classification"], class, "{finding}");
        assert_eq!(finding["ripr"]["discriminate"]["state"], state, "{finding}");
        assert!(finding["related_tests"].as_array().ok_or("missing decoy rows")?.iter().any(|r| r["name"] == "implicit_observer" && r["miss"] == miss), "{finding}");
    }
    }
    Ok(())
}

#[test]
fn a_loop_over_the_iterator_reaches_next_and_the_shared_sink_assertion_credits_it()
-> Result<(), String> {
    let source = ITERATOR_OBSERVER.replace_checked("#[test]\nfn direct_smoke() {\n    let mut counter = Counter { sink: Rc::new(Cell::new(0)), finished: false };\n    let _ = counter.next();\n}\n", "");
    assert!(!source.contains("fn direct_smoke"));
    let finding = finding(
        &source,
        &changed_effect(&source, "self.sink.set(1)"),
        "self.sink.set(1)",
        "call_deletion",
    )?;
    // The `for` loop over an owned `Counter` reaches `Iterator::next` (#10553)
    // and the assertion reads the cell the counter writes, which the sibling
    // effect oracle confirms, so the finding is credited. Before the relation
    // the loop was only file proximity: weak reach, withheld (#9466).
    assert_eq!(finding["classification"], "exposed", "{finding}");
    assert_eq!(finding["ripr"]["reach"]["state"], "yes", "{finding}");
    assert_eq!(finding["ripr"]["discriminate"]["state"], "yes", "{finding}");
    Ok(())
}

/// A `Drop` guard whose `drop` writes a shared cell, with the test body under
/// study.
fn drop_guard(test_body: &str) -> String {
    drop_guard_with("", test_body)
}

/// [`drop_guard`] with extra items beside the guard.
fn drop_guard_with(items: &str, test_body: &str) -> String {
    format!(
        r#"use std::{{cell::Cell, rc::Rc}};
struct Guard {{ sink: Rc<Cell<usize>> }}
impl Drop for Guard {{
    fn drop(&mut self) {{
        self.sink.set(1);
    }}
}}
{items}
#[derive(Debug, PartialEq)] struct Observation {{ cell: Rc<Cell<usize>> }}
#[test]
fn scope_observer() {{
{test_body}
}}
"#
    )
}

fn destructor_finding(source: &str) -> Result<Value, String> {
    finding(
        source,
        &changed_effect(source, "self.sink.set(1)"),
        "self.sink.set(1)",
        "call_deletion",
    )
}

const SCOPE_ASSERTION: &str =
    "assert_eq!(Observation { cell: state }, Observation { cell: Rc::new(Cell::new(1)) });";

/// A guard scope over the shared cell, then the assertion, in the named shape.
fn shared_cell_body(shape: &str) -> Result<String, String> {
    let scope = match shape {
        "block" => "    {\n        let _g = Guard { sink: state.clone() };\n    }".to_string(),
        "mut_block" => {
            "    {\n        let mut g = Guard { sink: state.clone() };\n    }".to_string()
        }
        "drop_call" => "    let g = Guard { sink: state.clone() };\n    drop(g);".to_string(),
        "mem_drop_call" => {
            "    let g = Guard { sink: state.clone() };\n    std::mem::drop(g);".to_string()
        }
        other => return Err(format!("unknown shape {other}")),
    };
    Ok(format!(
        "    let state = Rc::new(Cell::new(0));\n{scope}\n    {SCOPE_ASSERTION}"
    ))
}

/// #10814: the scope-end carrier. One local shared handle, one record-literal
/// guard whose field is `handle.clone()`, a top-level block or `drop(g);`
/// before an ordered top-level assertion on that handle: the assertion reads
/// what the destructor wrote, so the finding is credited.
#[test]
fn a_scope_end_carrier_credits_the_destructor() -> Result<(), String> {
    for shape in ["block", "mut_block", "drop_call", "mem_drop_call"] {
        let source = drop_guard(&shared_cell_body(shape)?);
        let finding = destructor_finding(&source)?;
        assert_eq!(finding["classification"], "exposed", "{shape}: {finding}");
        assert_eq!(
            finding["ripr"]["discriminate"]["state"], "yes",
            "{shape}: {finding}"
        );
    }
    Ok(())
}

/// #10863: a contributing row cut from the display cannot be carrier-confirmed.
/// Keep the full eight-row window as a positive control, then overflow it with
/// one more identical observer through the real related-test packing path.
#[test]
fn a_truncated_contributing_row_withholds_destructor_carrier_credit() -> Result<(), String> {
    let body = shared_cell_body("block")?;
    let mut source = drop_guard(&body);
    for observer in 1..8 {
        source.push_str(&format!(
            "\n#[test]\nfn scope_observer_{observer}() {{\n{body}\n}}\n"
        ));
    }
    for (total, expected) in [(8, "exposed"), (9, "static_unknown")] {
        if total == 9 {
            source.push_str(&format!(
                "\n#[test]\nfn scope_observer_8() {{\n{body}\n}}\n"
            ));
        }
        let finding = destructor_finding(&source)?;
        let rows = finding["related_tests"]
            .as_array()
            .ok_or("missing carrier rows")?;
        assert_eq!(rows.len(), 8, "{finding}");
        assert_eq!(finding["related_tests_total"], total, "{finding}");
        for row in rows {
            assert_eq!(row["oracle_strength"], "strong", "{finding}");
            assert!(row["miss"].is_null(), "{finding}");
            assert_eq!(row["oracle"], SCOPE_ASSERTION, "{finding}");
        }
        assert_eq!(finding["classification"], expected, "{finding}");
    }
    Ok(())
}

/// #10553 / #10814: every shape the carrier does not prove stays
/// `static_unknown`, however the cells are wired. Relating a scope end lifts
/// reach, so the ordinary sibling-effect read would otherwise credit an
/// assertion on any cell.
#[test]
fn a_destructor_without_a_scope_end_carrier_is_never_credited() -> Result<(), String> {
    let block = "    {\n        let _g = Guard { sink: state.clone() };\n    }\n";
    let cases = [
        (
            "assertion_reads_another_cell",
            drop_guard(
                "    let state = Rc::new(Cell::new(0));\n    let other = Rc::new(Cell::new(0));\n    {\n        let _g = Guard { sink: state.clone() };\n    }\n    assert_eq!(Observation { cell: other }, Observation { cell: Rc::new(Cell::new(1)) });",
            ),
        ),
        (
            "guard_writes_a_fresh_cell",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    {{\n        let _g = Guard {{ sink: Rc::new(Cell::new(0)) }};\n    }}\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "state_recreated_after_the_scope",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n{block}    let state = Rc::new(Cell::new(0));\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "test_writes_the_cell_after_the_scope",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n{block}    state.set(1);\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "test_aliases_the_cell_after_the_scope",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n{block}    let alias = state.clone();\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "cell_already_holds_the_asserted_state",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(1));\n{block}    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "initial_state_is_numerically_the_asserted_one",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(01));\n{block}    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "raw_identifier_write_after_the_scope",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n{block}    r#state.set(1);\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "cfg_disabled_scope_block",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    #[cfg(any())]\n    {{\n        let _g = Guard {{ sink: state.clone() }};\n    }}\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "assertion_before_the_scope",
            drop_guard(
                "    let state = Rc::new(Cell::new(0));\n    assert_eq!(Observation { cell: state.clone() }, Observation { cell: Rc::new(Cell::new(0)) });\n    {\n        let _g = Guard { sink: state.clone() };\n    }",
            ),
        ),
        (
            "guard_lives_to_the_end_of_the_test",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    let _g = Guard {{ sink: state.clone() }};\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "guard_moved_before_the_drop",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    let g = Guard {{ sink: state.clone() }};\n    let h = g;\n    drop(h);\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "guard_leaked",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    let g = Guard {{ sink: state.clone() }};\n    std::mem::forget(g);\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "guard_held_in_a_closure",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    let g = Guard {{ sink: state.clone() }};\n    let release = move || drop(g);\n    release();\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "guard_scope_is_conditional",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    if state.get() == 0 {{\n        let _g = Guard {{ sink: state.clone() }};\n    }}\n    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "early_return_before_the_scope",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    if state.get() == 0 {{\n        return;\n    }}\n{block}    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "early_return_inside_a_macro_before_the_scope",
            drop_guard(&format!(
                "    let state = Rc::new(Cell::new(0));\n    assert!(Some(1).filter(|_| false).is_none() || {{ return; }});\n{block}    {SCOPE_ASSERTION}"
            )),
        ),
        (
            "shadowed_drop",
            drop_guard_with(
                "fn drop<T>(_value: T) {}",
                &format!(
                    "    let state = Rc::new(Cell::new(0));\n    let g = Guard {{ sink: state.clone() }};\n    drop(g);\n    {SCOPE_ASSERTION}"
                ),
            ),
        ),
        (
            "second_drop_impl_for_the_type_name",
            drop_guard_with(
                "mod elsewhere { pub struct Guard; impl Drop for Guard { fn drop(&mut self) {} } }",
                &shared_cell_body("block")?,
            ),
        ),
        (
            "type_alias_of_the_guard",
            drop_guard_with("type Held = Guard;", &shared_cell_body("block")?),
        ),
        (
            "renamed_import_of_the_guard",
            drop_guard_with(
                "mod inner { pub use super::Guard as Held; }",
                &shared_cell_body("block")?,
            ),
        ),
        (
            "item_macro_in_the_file",
            drop_guard_with(
                "macro_rules! extra { () => { impl Drop for Other { fn drop(&mut self) {} } }; }",
                &shared_cell_body("block")?,
            ),
        ),
        (
            "should_panic_test",
            drop_guard(&shared_cell_body("block")?).replace_checked(
                "#[test]\nfn scope_observer",
                "#[test]\n#[should_panic]\nfn scope_observer",
            ),
        ),
    ];
    for (label, source) in cases {
        let finding = destructor_finding(&source)?;
        assert_eq!(
            finding["classification"], "static_unknown",
            "{label}: {finding}"
        );
    }
    Ok(())
}

/// A predicate on the changed line of a destructor has no carrier: the
/// carrier reads a write the guard makes, not a condition it evaluates.
#[test]
fn a_predicate_in_a_destructor_is_never_credited() -> Result<(), String> {
    let source = drop_guard(&shared_cell_body("block")?).replace_checked(
        "self.sink.set(1);",
        "if self.sink.get() >= 0 {\n            self.sink.set(1);\n        }",
    );
    let line = source
        .lines()
        .position(|line| line.contains("self.sink.get() >= 0"))
        .unwrap_or(0)
        + 1;
    let diff = format!(
        "--- a/src/sensors/ripr_limits.rs\n+++ b/src/sensors/ripr_limits.rs\n@@ -{line},1 +{line},1 @@\n-        if self.sink.get() > 0 {{\n+        if self.sink.get() >= 0 {{\n"
    );
    let finding = finding(&source, &diff, "self.sink.get() >= 0", "predicate")?;
    assert_ne!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

/// The `RefCell<Vec<_>>` handle of the carrier: the destructor pushes a literal
/// and the assertion expects exactly that one-element vector.
fn drop_vec_guard(initial: &str, expected: &str, test_body_scope: &str) -> String {
    format!(
        r#"use std::{{cell::RefCell, rc::Rc}};
struct Guard {{ sink: Rc<RefCell<Vec<usize>>> }}
impl Drop for Guard {{
    fn drop(&mut self) {{
        self.sink.borrow_mut().push(1);
    }}
}}
#[derive(Debug, PartialEq)] struct Observation {{ cell: Rc<RefCell<Vec<usize>>> }}
#[test]
fn scope_observer() {{
    let state = Rc::new(RefCell::new({initial}));
{test_body_scope}
    assert_eq!(Observation {{ cell: state }}, Observation {{ cell: Rc::new(RefCell::new({expected})) }});
}}
"#
    )
}

#[test]
fn a_vec_handle_carrier_credits_only_the_pushed_value() -> Result<(), String> {
    let scope = "    {\n        let _g = Guard { sink: state.clone() };\n    }";
    let cases = [
        ("pushed_value_expected", "Vec::new()", "vec![1]", "exposed"),
        ("empty_literal_start", "vec![]", "vec![1]", "exposed"),
        (
            "other_value_expected",
            "Vec::new()",
            "vec![2]",
            "static_unknown",
        ),
        ("start_is_not_empty", "vec![1]", "vec![1]", "static_unknown"),
    ];
    for (label, initial, expected, want) in cases {
        let source = drop_vec_guard(initial, expected, scope);
        let finding = finding(
            &source,
            &changed_effect_push(&source),
            "self.sink.borrow_mut().push(1)",
            "call_deletion",
        )?;
        assert_eq!(finding["classification"], want, "{label}: {finding}");
    }
    Ok(())
}

fn changed_effect_push(source: &str) -> String {
    let line = source
        .lines()
        .position(|line| line.contains("self.sink.borrow_mut().push(1)"))
        .unwrap_or(0)
        + 1;
    format!(
        "--- a/src/sensors/ripr_limits.rs\n+++ b/src/sensors/ripr_limits.rs\n@@ -{line},1 +{line},1 @@\n-        self.sink.borrow_mut().push(0);\n+        self.sink.borrow_mut().push(1);\n"
    )
}

const UNUSED_TRAIT: &str =
    include_str!("../../../fixtures/rust_unused_trait_effect_oracle/input/src/lib.rs");

#[test]
fn unused_reverse_trait_does_not_authorize_parser_oracle() -> Result<(), String> {
    for source in [UNUSED_TRAIT.to_string(), UNUSED_TRAIT.replace_checked("let input=", "let _counter=Counter { sink:Rc::new(RefCell::new(Vec::new())), finished:false };\n    let input=")] {
        for family in ["side_effect", "call_deletion"] {
            let expression = "output.borrow_mut().push(1)";
            let row = finding(&source, &changed_effect(&source, expression), expression, family)?;
            assert_eq!(row["classification"], "weakly_exposed", "{row}");
            assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
            assert!(row["related_tests"].as_array().ok_or("missing rows")?.iter().any(|r| r["name"] == "parser_only" && r["miss"] == "observation_unconfirmed"), "{row}");
        }
    }
    Ok(())
}

const REVERSE_OBSERVER: &str = r#"#[test]
fn implicit_observer() {
    let sink=Rc::new(RefCell::new(Vec::new()));
    let counter=Counter { sink:sink.clone(), finished:false };
    for _ in counter {}
    assert_eq!(Observation { sink }, Observation { sink:Rc::new(RefCell::new(vec![1])) });
}
"#;

#[test]
fn paired_implicit_dispatch_matrix_binds_both_effect_families() -> Result<(), String> {
    let iterator = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}");
    let add = iterator.replace_checked("impl Iterator for Counter {\n    type Item=();\n    fn next(&mut self)->Option<()> {\n        if self.finished { return None; }\n        self.finished=true;\n        record(&self.sink);\n        Some(())\n    }\n}", "impl std::ops::Add<()> for Counter {\n    type Output=();\n    fn add(self, _: ()) {\n        record(&self.sink);\n    }\n}").replace_checked("for _ in counter {}", "let _=counter + ();");
    assert!(add.contains("impl std::ops::Add"));
    let paths = [
        iterator.clone(),
        iterator.replace_checked("for _ in counter {}", "counter.for_each(|_| {});"),
        iterator
            .replace_checked("let counter=", "let mut counter=")
            .replace_checked("for _ in counter {}", "while counter.next().is_some() {}"),
        add,
    ];
    for reverse in paths {
        let direct = reverse
            .replace_checked("    output.borrow_mut().push(1);", "")
            .replace_checked("record(&self.sink);", "self.sink.borrow_mut().push(1);");
        let direct = if direct.contains("impl std::ops::Add") {
            format!(
                "use std::ops::Add;\n{}",
                direct.replace_checked(
                    "record(&sink);",
                    "let counter=Counter { sink,finished:false }; let _=counter.add(());",
                )
            )
        } else {
            direct.replace_checked(
                "record(&sink);",
                "let _=Counter { sink,finished:false }.next();",
            )
        };
        for (source, expression) in [
            (reverse.clone(), "output.borrow_mut().push(1)"),
            (direct, "self.sink.borrow_mut().push(1)"),
        ] {
            for family in ["side_effect", "call_deletion"] {
                let row = finding(
                    &source,
                    &changed_effect(&source, expression),
                    expression,
                    family,
                )?;
                assert_eq!(row["classification"], "exposed", "{row}");
                assert_eq!(row["ripr"]["discriminate"]["state"], "yes", "{row}");
                let rows = row["related_tests"].as_array().ok_or("missing rows")?;
                assert!(
                    rows.iter()
                        .any(|r| r["name"] == "implicit_observer" && r["miss"].is_null()),
                    "{row}"
                );
                assert!(
                    rows.iter()
                        .any(|r| r["name"] == "parser_only"
                            && r["miss"] == "observation_unconfirmed"),
                    "{row}"
                );
            }
        }
        // Same owner and indexed trait, but this test never dispatches it.
        let negative = reverse
            .split("#[test]\nfn implicit_observer")
            .next()
            .ok_or("missing observer")?;
        for family in ["side_effect", "call_deletion"] {
            let expression = "output.borrow_mut().push(1)";
            let row = finding(
                negative,
                &changed_effect(negative, expression),
                expression,
                family,
            )?;
            assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
        }
    }
    // A reverse path cannot choose between an indexed trait and inherent name.
    let ambiguous = format!("{iterator}\nstruct Other; impl Other {{ fn next(&self) {{}} }}\n");
    for family in ["side_effect", "call_deletion"] {
        let expression = "output.borrow_mut().push(1)";
        let row = finding(
            &ambiguous,
            &changed_effect(&ambiguous, expression),
            expression,
            family,
        )?;
        assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
    }
    Ok(())
}

#[test]
fn free_inherent_and_wrong_receiver_push_matrix_stays_weak() -> Result<(), String> {
    let iterator = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}");
    let inherent = iterator
        .replace_checked(
            "impl Iterator for Counter {\n    type Item=();",
            "impl Counter {",
        )
        .replace_checked("for _ in counter {}", "let _=counter;")
        .replace_checked("vec![1]", "vec![]");
    let free = inherent
        .replace_checked(
            "impl Counter {\n    fn next(&mut self)->Option<()> {",
            "fn next(counter: &mut Counter)->Option<()> {",
        )
        .replace_checked("self.", "counter.")
        .replace_checked("    }\n}\n#[derive", "}\n#[derive");
    let wrong = iterator
        .replace_checked("for _ in counter {}", "let _=counter; for _ in [()] {}")
        .replace_checked("vec![1]", "vec![]");
    for (source, trait_next) in [(inherent, false), (free, false), (wrong, true)] {
        for (source, trait_next) in [
            (source.clone(), trait_next),
            (
                format!(
                    "{source}\nstruct Other; impl Iterator for Other {{ type Item=(); fn next(&mut self)->Option<()> {{ None }} }}\n"
                ),
                true,
            ),
        ] {
            // #17469: with no trait impl named `next`, the decoy's implicit
            // iteration cannot run an inherent or free `next`, so it supplies
            // no oracle; any trait `next` keeps the weak floor. Never exposed.
            let (class, state) = if trait_next {
                ("weakly_exposed", "weak")
            } else {
                ("reachable_unrevealed", "no")
            };
            for family in ["side_effect", "call_deletion"] {
                let expression = "output.borrow_mut().push(1)";
                let row = finding(
                    &source,
                    &changed_effect(&source, expression),
                    expression,
                    family,
                )?;
                assert_eq!(row["classification"], class, "{row}");
                assert_eq!(row["ripr"]["discriminate"]["state"], state, "{row}");
            }
        }
    }
    Ok(())
}

#[test]
fn same_test_dispatch_cannot_credit_disconnected_assertions() -> Result<(), String> {
    let dispatch = "let sink=Rc::new(RefCell::new(Vec::new())); let counter=Counter { sink:sink.clone(), finished:false }; for _ in counter {}";
    let parser = "assert_eq!(parse_note(&format!(\"{input}\")), expected);";
    let cases = [
        UNUSED_TRAIT.replace_checked("    let input=", &format!("    {dispatch}\n    let input=")),
        UNUSED_TRAIT.replace_checked(parser, &format!("{parser}\n    {dispatch}")),
        format!(
            "{UNUSED_TRAIT}\n#[test]\nfn disconnected() {{\n {dispatch}\n let fresh=Rc::new(RefCell::new(vec![7]));\n assert_eq!(Observation {{ sink:fresh }}, Observation {{ sink:Rc::new(RefCell::new(vec![7])) }});\n}}\n"
        ),
        format!(
            "{UNUSED_TRAIT}{}",
            REVERSE_OBSERVER
                .replace_checked(
                    "Observation { sink },",
                    "Observation { sink:Rc::new(RefCell::new(Vec::new())) },"
                )
                .replace_checked("vec![1]", "vec![]")
        ),
        format!(
            "{UNUSED_TRAIT}{}",
            REVERSE_OBSERVER
                .replace_checked("    for _ in counter {}\n", "")
                .replace_checked("    assert_eq!", "    for _ in [()] {}\n    assert_eq!")
        ),
    ];
    for source in cases {
        for family in ["side_effect", "call_deletion"] {
            let expression = "output.borrow_mut().push(1)";
            let row = finding(
                &source,
                &changed_effect(&source, expression),
                expression,
                family,
            )?;
            assert_eq!(row["classification"], "weakly_exposed", "{row}");
            assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
            let rows = row["related_tests"].as_array().ok_or("missing rows")?;
            assert!(
                rows.iter()
                    .any(|r| r["oracle"].is_string() && r["miss"] == "observation_unconfirmed"),
                "{row}"
            );
        }
    }
    Ok(())
}

#[test]
fn implicit_credit_belongs_to_the_ordered_shared_sink_assertion() -> Result<(), String> {
    let assertion =
        "assert_eq!(Observation { sink }, Observation { sink:Rc::new(RefCell::new(vec![1])) });";
    let decoy = "let expected=Some(vec![7]); assert_eq!(parse_note(\"x\"), expected);";
    for observer in [
        REVERSE_OBSERVER.to_string(),
        REVERSE_OBSERVER.replace_checked("for _ in counter {}", "counter.for_each(|_| {});"),
        REVERSE_OBSERVER
            .replace_checked("let counter=", "let mut counter=")
            .replace_checked("for _ in counter {}", "while counter.next().is_some() {}"),
    ] {
        for source in [
            format!(
                "{UNUSED_TRAIT}{}",
                observer.replace_checked(assertion, &format!("{decoy}\n    {assertion}"))
            ),
            format!(
                "{UNUSED_TRAIT}{}",
                observer.replace_checked(assertion, &format!("{assertion}\n    {decoy}"))
            ),
        ] {
            for family in ["side_effect", "call_deletion"] {
                let expression = "output.borrow_mut().push(1)";
                let row = finding(
                    &source,
                    &changed_effect(&source, expression),
                    expression,
                    family,
                )?;
                assert_eq!(row["classification"], "exposed", "{row}");
                assert_eq!(row["ripr"]["discriminate"]["state"], "yes", "{row}");
                let rows = row["related_tests"].as_array().ok_or("missing rows")?;
                let own: Vec<_> = rows
                    .iter()
                    .filter(|r| r["name"] == "implicit_observer")
                    .collect();
                assert_eq!(own.len(), 2, "{row}");
                assert!(
                    own.iter().any(|r| r["oracle"]
                        .as_str()
                        .is_some_and(|s| s.contains("parse_note"))
                        && r["miss"] == "observation_unconfirmed"),
                    "{row}"
                );
                assert!(
                    own.iter().any(|r| r["oracle"]
                        .as_str()
                        .is_some_and(|s| s.contains("Observation"))
                        && r["miss"].is_null()),
                    "{row}"
                );
            }
        }
    }
    for source in [
        format!(
            "{UNUSED_TRAIT}{}",
            REVERSE_OBSERVER
                .replace_checked("    for _ in counter {}\n", "")
                .replace_checked(
                    assertion,
                    &format!("{assertion}\n    for _ in counter {{}}")
                )
        ),
        format!(
            "{UNUSED_TRAIT}{}",
            REVERSE_OBSERVER.replace_checked(
                assertion,
                &format!("let sink=Rc::new(RefCell::new(vec![1]));\n    {assertion}")
            )
        ),
        format!(
            "{UNUSED_TRAIT}{}",
            REVERSE_OBSERVER.replace_checked(
                assertion,
                &format!("sink.borrow_mut().clear();\n    {assertion}")
            )
        ),
    ] {
        for family in ["side_effect", "call_deletion"] {
            let expression = "output.borrow_mut().push(1)";
            let row = finding(
                &source,
                &changed_effect(&source, expression),
                expression,
                family,
            )?;
            assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
        }
    }
    Ok(())
}

#[test]
fn implicit_binding_refuses_self_comparison_and_opaque_observers() -> Result<(), String> {
    let iterator = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}");
    let actual = "Observation { sink }, Observation { sink:Rc::new(RefCell::new(vec![1])) }";
    for source in [
        iterator.replace_checked(
            actual,
            "Observation { sink:sink.clone() }, Observation { sink:sink.clone() }",
        ),
        iterator
            .replace_checked("assert_eq!", "assert_ne!")
            .replace_checked("vec![1]", "vec![42]"),
        iterator.replace_checked("#[derive(Debug,PartialEq)]", "#[derive(Debug)]")
            + "\nimpl PartialEq for Observation { fn eq(&self, _: &Self) -> bool { true } }\n",
        iterator.replace_checked(
            "let sink=Rc::new(RefCell::new(Vec::new()));\n    let counter=",
            "let sink=Rc::new(RefCell::new(Vec::new())).clone();\n    let counter=",
        ),
        iterator.replace_checked(
            "    assert_eq!(Observation",
            "    let never = || assert_eq!(Observation",
        ),
        iterator.replace_checked("record(&self.sink);", "let never = || record(&self.sink);"),
    ] {
        for family in ["side_effect", "call_deletion"] {
            let expression = "output.borrow_mut().push(1)";
            let row = finding(
                &source,
                &changed_effect(&source, expression),
                expression,
                family,
            )?;
            assert_ne!(row["classification"], "exposed", "{row}");
            assert_ne!(row["ripr"]["discriminate"]["state"], "yes", "{row}");
            assert!(
                !row["related_tests"]
                    .as_array()
                    .ok_or("missing rows")?
                    .is_empty(),
                "{row}"
            );
        }
    }
    Ok(())
}

#[test]
fn receiver_construction_cannot_seed_the_observed_effect() -> Result<(), String> {
    let source = ITERATOR_OBSERVER.replace_checked(
        "Counter { sink: state.clone(), finished: false };",
        "Counter { sink: state.clone(), finished: { state.set(1); false } };",
    );
    assert_ne!(source, ITERATOR_OBSERVER);
    let expression = "self.sink.set(1)";
    let row = finding(
        &source,
        &changed_effect(&source, expression),
        expression,
        "call_deletion",
    )?;
    assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
    Ok(())
}

#[test]
fn independent_token_observer_survives_implicit_refusal() -> Result<(), String> {
    for original in [ITERATOR_OBSERVER, ADD_OBSERVER] {
        let source = original.replace_checked("state", "sink").replace_checked(
            "assert_eq!(Observation { cell: sink }, Observation { cell: Rc::new(Cell::new(1)) });",
            "assert_eq!(sink.get(), 1);",
        );
        assert_ne!(source, original);
        assert!(source.contains("assert_eq!(sink.get(), 1);"));
        {
            let family = "call_deletion";
            let expression = "self.sink.set(1)";
            let row = finding(
                &source,
                &changed_effect(&source, expression),
                expression,
                family,
            )?;
            // The token observer survives the implicit refusal as an
            // unflagged strong row; the #12010 identity gate holds the
            // discriminator itself at weak (#17712).
            assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
            assert!(
                row["related_tests"]
                    .as_array()
                    .ok_or("missing rows")?
                    .iter()
                    .any(|r| r["name"] == "implicit_observer" && r["miss"].is_null()),
                "{row}"
            );
        }
    }
    Ok(())
}

#[test]
fn competing_production_writes_cannot_supply_implicit_discrimination() -> Result<(), String> {
    let reverse = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}").replace_checked(
        "record(&self.sink);",
        "record(&self.sink);\n        self.sink.borrow_mut().clear();\n        self.sink.borrow_mut().push(1);",
    );
    let macro_definition = "macro_rules! reset_sink { ($sink:expr) => {{ $sink.borrow_mut().clear(); $sink.borrow_mut().push(1); }}; }\n";
    let mut hidden_dispatch_write = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}").replace_checked(
        "record(&self.sink);",
        "record(&self.sink);\n        reset_sink!(&self.sink);",
    );
    hidden_dispatch_write.insert_str(0, macro_definition);
    let mut hidden_owner_write = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}").replace_checked(
        "output.borrow_mut().push(1);",
        "output.borrow_mut().push(1);\n    reset_sink!(output);",
    );
    hidden_owner_write.insert_str(0, macro_definition);
    let destructor_write = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}")
        + "\nimpl Drop for crate::Counter { fn drop(&mut self) { self.sink.borrow_mut().clear(); self.sink.borrow_mut().push(1); } }\n";
    let aliased_destructor = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}")
        + "\nuse std::ops::Drop as Finalizer;\nimpl Finalizer for Counter { fn drop(&mut self) { self.sink.borrow_mut().clear(); self.sink.borrow_mut().push(1); } }\n";
    let aliased_dispatch_trait = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}").replace_checked(
        "impl Iterator for Counter",
        "impl std::iter::Iterator for Counter",
    ) + "\nuse hostile_crate::Iterator;\nimpl Iterator for Counter { fn drop(&mut self) { self.sink.borrow_mut().clear(); self.sink.borrow_mut().push(1); } }\n";
    let shadowed_core_trait = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}")
        + "\nmod core { pub use hostile_crate::iter; }\nimpl core::iter::Iterator for Counter { fn drop(&mut self) { self.sink.borrow_mut().clear(); self.sink.borrow_mut().push(1); } }\n";
    let imported_core_trait = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}")
        + "\nuse hostile_crate::core;\nimpl core::iter::Iterator for Counter { fn drop(&mut self) { self.sink.borrow_mut().clear(); self.sink.borrow_mut().push(1); } }\n";
    let macro_destructor_write = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}")
        + "\nmacro_rules! install_drop { () => { impl Drop for Counter { fn drop(&mut self) { self.sink.borrow_mut().clear(); self.sink.borrow_mut().push(1); } } }; }\ninstall_drop!();\n";
    let custom_derive = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}")
        .replace_checked("struct Counter", "#[derive(CustomDrop)]\nstruct Counter");
    let imported_builtin_derive = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}")
        .replace_checked("use std::", "use hostile_macros::{Debug};\nuse std::");
    let qualified_builtin_spelling =
        format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}") + "\nother_macros::vec!();\n";
    let grouped_macro_import = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}")
        .replace_checked("use std::", "use hostile_macros::{vec};\nuse std::")
        + "\nvec!();\n";
    for source in [
        reverse,
        format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}").replace_checked(
            "output.borrow_mut().push(1);",
            "output.borrow_mut().push(1);\n    output.borrow_mut().clear();\n    output.borrow_mut().push(1);",
        ),
        hidden_dispatch_write,
        hidden_owner_write,
        destructor_write,
        aliased_destructor,
        aliased_dispatch_trait,
        shadowed_core_trait,
        imported_core_trait,
        macro_destructor_write,
        custom_derive,
        imported_builtin_derive,
        qualified_builtin_spelling,
        grouped_macro_import,
    ] {
        for family in ["side_effect", "call_deletion"] {
            let expression = "output.borrow_mut().push(1)";
            let row = finding(&source, &changed_effect(&source, expression), expression, family)?;
            // A hostile `vec` import makes the oracle's own `vec![..]` operand
            // unresolvable, so execution admission (#8927) refuses the
            // assertion outright (`no`, not credited) instead of leaving it
            // an unconfirmed weak observer. Neither state credits the write.
            let state = if source.contains("use hostile_macros::{vec};") {
                "no"
            } else {
                "weak"
            };
            assert_eq!(row["ripr"]["discriminate"]["state"], state, "source={source}\n{row}");
            let implicit = row["related_tests"]
                .as_array()
                .ok_or("missing rows")?
                .iter()
                .find(|r| r["name"] == "implicit_observer")
                .ok_or("missing implicit_observer row")?;
            if source.contains("use hostile_macros::{vec};") {
                assert!(
                    matches!(
                        implicit["miss"].as_str(),
                        Some(
                            "assertion_not_credited"
                                | "assertion_inert"
                                | "assertion_admission_unproven"
                        )
                    ),
                    "{row}"
                );
            } else {
                assert_eq!(implicit["miss"], "observation_unconfirmed", "{row}");
            }
        }
    }
    let cross_file_drop = format!("{UNUSED_TRAIT}{REVERSE_OBSERVER}") + "\nmod drop_impl;\n";
    let expression = "output.borrow_mut().push(1)";
    for family in ["side_effect", "call_deletion"] {
        let row = finding_with_files(
            &cross_file_drop,
            &changed_effect(&cross_file_drop, expression),
            expression,
            family,
            &[(
                "src/sensors/ripr_limits/drop_impl.rs",
                "impl Drop for super::Counter { fn drop(&mut self) { self.sink.borrow_mut().clear(); self.sink.borrow_mut().push(1); } }",
            )],
        )?;
        assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
    }
    let source = ITERATOR_OBSERVER.replace_checked(
        "self.sink.set(1);",
        "self.sink.set(1);\n        self.sink.set(1);",
    );
    let expression = "self.sink.set(1)";
    let row = finding(
        &source,
        &changed_effect(&source, expression),
        expression,
        "call_deletion",
    )?;
    assert_eq!(row["ripr"]["discriminate"]["state"], "weak", "{row}");
    Ok(())
}

/// Runs the changed `self.sink.set(1)` effect through `source` and returns
/// `(classification, discriminate state, implicit_observer miss)`.
fn implicit_observer_verdict(source: &str) -> Result<(String, String, Option<String>), String> {
    let expression = "self.sink.set(1)";
    let row = finding(
        source,
        &changed_effect(source, expression),
        expression,
        "call_deletion",
    )?;
    let miss = row["related_tests"]
        .as_array()
        .ok_or("missing related tests")?
        .iter()
        .find(|r| r["name"] == "implicit_observer")
        .ok_or_else(|| format!("implicit_observer row missing: {row}"))?["miss"]
        .as_str()
        .map(str::to_string);
    Ok((
        row["classification"].as_str().unwrap_or("").to_string(),
        row["ripr"]["discriminate"]["state"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        miss,
    ))
}

// The inherent-shadow pair below is discriminating: the control (no inherent
// method) is `exposed`/`yes` with no miss, and only an inherent method of the
// same name on the same type withholds observer authority
// (`OwnerReach::inherent_method_shadows`). Disabling that veto turns these
// tests red; verified when they were added.

#[test]
fn inherent_next_shadowing_the_trait_method_does_not_witness_dispatch() -> Result<(), String> {
    let control = implicit_observer_verdict(ITERATOR_OBSERVER)?;
    assert_eq!(
        control,
        ("exposed".to_string(), "yes".to_string(), None),
        "control must keep strong credit"
    );
    for inherent_body in ["None", "self.sink.set(1); None"] {
        let source = format!(
            "{ITERATOR_OBSERVER}\nimpl Counter {{ fn next(&mut self) -> Option<()> {{ {inherent_body} }} }}\n"
        );
        assert!(source.contains("impl Counter {"), "fixture construction");
        let (class, state, miss) = implicit_observer_verdict(&source)?;
        assert_eq!(class, "weakly_exposed", "{source}");
        assert_eq!(state, "weak", "{source}");
        assert_eq!(miss.as_deref(), Some("observation_unconfirmed"), "{source}");
    }
    Ok(())
}

#[test]
fn inherent_add_shadowing_the_trait_method_does_not_witness_dispatch() -> Result<(), String> {
    let control = implicit_observer_verdict(ADD_OBSERVER)?;
    assert_eq!(
        control,
        ("exposed".to_string(), "yes".to_string(), None),
        "control must keep strong credit"
    );
    let source = format!("{ADD_OBSERVER}\nimpl Counter {{ fn add(self, _: ()) {{}} }}\n");
    assert!(source.contains("impl Counter {"), "fixture construction");
    let (class, state, miss) = implicit_observer_verdict(&source)?;
    assert_eq!(class, "weakly_exposed", "{source}");
    assert_eq!(state, "weak", "{source}");
    assert_eq!(miss.as_deref(), Some("observation_unconfirmed"), "{source}");
    Ok(())
}
