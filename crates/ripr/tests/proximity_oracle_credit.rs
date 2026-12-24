//! #9167: a same-file test that cannot reach the owner supplies no oracle while
//! another related test reaches the owner.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const FIXTURE_SOURCE: &str =
    include_str!("../../../fixtures/proximity_unrelated_oracle_not_credited/input/src/lib.rs");

fn finding(source: &str) -> Result<Value, String> {
    finding_for(
        source,
        include_str!("../../../fixtures/proximity_unrelated_oracle_not_credited/diff.patch"),
        "input + 2",
    )
}

fn finding_for(source: &str, diff_text: &str, expression: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-proximity-oracle-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(scratch.0.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        scratch.0.join("Cargo.toml"),
        include_str!("../../../fixtures/proximity_unrelated_oracle_not_credited/input/Cargo.toml"),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let diff = scratch.0.join("change.diff");
    std::fs::write(&diff, diff_text).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff),
        mode: Mode::Fast,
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
        .find(|f| f["probe"]["expression"] == expression)
        .cloned()
        .ok_or_else(|| "missing return-value finding".to_string())
}

#[test]
fn unrelated_same_file_assertion_cannot_supply_the_oracle() -> Result<(), String> {
    let actual = finding(FIXTURE_SOURCE)?;
    // Fixture construction: the owner is called by an assertion-free test.
    let rows = actual["related_tests"].as_array().ok_or("missing rows")?;
    assert!(
        rows.iter().any(|r| r["name"] == "make_smoke"
            && r["relation_reason"] == "direct_owner_call"
            && r["oracle_strength"] == "none"),
        "make_smoke must be the assertion-free owner caller: {rows:?}"
    );
    assert_eq!(actual["classification"], "reachable_unrevealed");
    assert_eq!(actual["ripr"]["observe"]["state"], "no");
    // The unrelated assertion stays visible but uncredited.
    let decoys: Vec<_> = rows.iter().filter(|r| r["name"] == "other_test").collect();
    assert_eq!(decoys.len(), 1, "the unrelated assertion row must remain");
    assert_eq!(decoys[0]["relation_reason"], "same_test_file");
    assert_eq!(decoys[0]["miss"], "no_call_path");
    Ok(())
}

#[test]
fn same_file_test_that_reaches_the_owner_through_a_helper_keeps_credit() -> Result<(), String> {
    // Discriminating alternate: `other_test` now reaches `make` through a
    // helper, so its exact assertion may observe the change.
    let source = FIXTURE_SOURCE
        .replace("assert_eq!(other(1), 2);", "assert_eq!(via_helper(1), 3);")
        + "\nfn via_helper(x: u8) -> u8 {\n    make(x)\n}\n";
    let actual = finding(&source)?;
    assert_eq!(actual["ripr"]["observe"]["state"], "yes");
    let rows = actual["related_tests"].as_array().ok_or("missing rows")?;
    assert!(
        rows.iter()
            .any(|r| r["name"] == "other_test" && r["miss"] != "no_call_path"),
        "a test reaching the owner through a helper must keep oracle credit: {rows:?}"
    );
    Ok(())
}

/// Review of #9225: a same-file test that reaches the owner through a
/// production function and a `macro_rules!` hop (outer -> call_inner! -> inner)
/// is not unrelated; the name walk cannot see that hop, so it keeps credit,
/// and a chain past the walk bound does too.
#[test]
fn production_macro_hop_keeps_proximity_credit() -> Result<(), String> {
    let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn inner(x: u8) -> u8 {\n-    x + 1\n+    x + 2\n }\n";
    let source = "pub fn inner(x: u8) -> u8 {\n    x + 2\n}\n\nmacro_rules! call_inner {\n    ($x:expr) => {\n        inner($x)\n    };\n}\n\npub fn outer(x: u8) -> u8 {\n    call_inner!(x)\n}\n\npub fn smoke() -> u8 {\n    inner(1)\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn smoke_test() {\n        let _ = smoke();\n    }\n\n    #[test]\n    fn outer_triples() {\n        assert_eq!(outer(4), 6);\n    }\n}\n";
    let actual = finding_for(source, diff, "x + 2")?;
    let rows = actual["related_tests"].as_array().ok_or("missing rows")?;
    let outer = rows
        .iter()
        .find(|r| r["name"] == "outer_triples")
        .ok_or("missing outer_triples row")?;
    assert_ne!(
        outer["miss"], "no_call_path",
        "a macro hop to the owner is not an unrelated test: {outer:?}"
    );
    Ok(())
}

/// Review of #9225: the macro hop can sit above a helper
/// (`outer -> call_helper!(x) -> helper -> inner`); the macro body names
/// `helper`, not the owner, and the row still keeps credit.
#[test]
fn macro_hop_above_a_helper_keeps_proximity_credit() -> Result<(), String> {
    let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn inner(x: u8) -> u8 {\n-    x + 1\n+    x + 2\n }\n";
    let source = "pub fn inner(x: u8) -> u8 {\n    x + 2\n}\n\npub fn helper(x: u8) -> u8 {\n    inner(x)\n}\n\nmacro_rules! call_helper {\n    ($x:expr) => {\n        helper($x)\n    };\n}\n\npub fn outer(x: u8) -> u8 {\n    call_helper!(x)\n}\n\npub fn smoke() -> u8 {\n    inner(1)\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn smoke_test() {\n        let _ = smoke();\n    }\n\n    #[test]\n    fn outer_triples() {\n        assert_eq!(outer(4), 6);\n    }\n}\n";
    let actual = finding_for(source, diff, "x + 2")?;
    assert_row_not_no_call_path(&actual, "outer_triples")
}

/// The walk past `MAX_TRANSITIVE_DEPTH`: a chain of seven callers above the
/// owner is beyond the name walk's bound and keeps credit.
#[test]
fn chain_past_the_walk_bound_keeps_proximity_credit() -> Result<(), String> {
    let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn inner(x: u8) -> u8 {\n-    x + 1\n+    x + 2\n }\n";
    let mut source = String::from(
        "pub fn inner(x: u8) -> u8 {\n    x + 2\n}\n\npub fn smoke() -> u8 {\n    inner(1)\n}\n\n",
    );
    let mut callee = "inner".to_string();
    for level in 1..=7 {
        let name = format!("hop{level}");
        source.push_str(&format!(
            "pub fn {name}(x: u8) -> u8 {{\n    {callee}(x)\n}}\n\n"
        ));
        callee = name;
    }
    source.push_str(&format!("#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn smoke_test() {{\n        let _ = smoke();\n    }}\n\n    #[test]\n    fn deep_triples() {{\n        assert_eq!({callee}(4), 6);\n    }}\n}}\n"));
    let actual = finding_for(&source, diff, "x + 2")?;
    assert_row_not_no_call_path(&actual, "deep_triples")
}

fn assert_row_not_no_call_path(finding: &Value, test: &str) -> Result<(), String> {
    let rows = finding["related_tests"].as_array().ok_or("missing rows")?;
    let row = rows
        .iter()
        .find(|r| r["name"] == test)
        .ok_or_else(|| format!("missing {test} row: {rows:?}"))?;
    assert_ne!(
        row["miss"], "no_call_path",
        "an untraced path to the owner is not an unrelated test: {row:?}"
    );
    Ok(())
}

const GRID_SOURCE: &str = include_str!(
    "../../../fixtures/rust-verdict-corpus/subjects/authored-grid-delete/src/lib.rs.txt"
);
const GRID_DIFF: &str =
    include_str!("../../../fixtures/rust-verdict-corpus/cases/grid-delete-none.diff");

fn grid_source() -> String {
    let after = GRID_SOURCE.replace(
        "self.evictions = self.evictions + 1;",
        "self.evictions += 1;",
    );
    assert_ne!(after, GRID_SOURCE);
    after
}

fn grid_row<'a>(finding: &'a Value, name: &str) -> Result<&'a Value, String> {
    let rows = finding["related_tests"]
        .as_array()
        .ok_or("missing grid rows")?;
    let mut matching = rows.iter().filter(|row| row["name"] == name);
    let row = matching.next().ok_or_else(|| format!("missing {name}"))?;
    assert!(matching.next().is_none(), "ambiguous {name}");
    Ok(row)
}

#[test]
fn grid_file_neighbors_have_a_reach_miss_beside_the_eviction_caller() -> Result<(), String> {
    let actual = finding_for(&grid_source(), GRID_DIFF, "self.evictions += 1")?;
    assert_eq!(actual["classification"], "reachable_unrevealed");
    assert_eq!(actual["ripr"]["observe"]["state"], "no");
    assert_eq!(actual["oracle_strength"], "none");
    assert_eq!(actual["oracle_kind"], "unknown");
    let smoke = grid_row(&actual, "eviction_smoke")?;
    assert_eq!(smoke["relation_reason"], "direct_owner_call");
    assert_eq!(smoke["miss"], "no_assertion");
    for neighbor in [
        "one_hit_counts_one",
        "miss_table",
        "reads_never_decrease",
        "writes_are_counted",
    ] {
        let row = grid_row(&actual, neighbor)?;
        assert_eq!(row["relation_reason"], "same_test_file");
        assert_eq!(row["miss"], "no_call_path", "{row}");
        assert!(row["miss_support"].is_null());
    }
    Ok(())
}

#[test]
fn an_unchecked_field_write_uses_the_callers_body_for_placement() -> Result<(), String> {
    let source = grid_source();
    let (owner, _) = source
        .split_once("#[cfg(test)]")
        .ok_or("missing grid tests")?;
    let neighbor = r#"
    #[test]
    fn one_hit_counts_one() {
        let mut stats = CONSTRUCTOR;
        stats.record_hit();
        assert_eq!(stats.hits, 1);
    }
"#;
    let caller = r#"
    #[test]
    fn eviction_smoke() {
        let mut stats = Stats::default();
        stats.record_eviction();
        AFTER_CALL
    }
"#;
    for constructor in [
        Some("Stats::default()"),
        Some("Stats { hits: 0, misses: 0, reads: 0, writes: 0, evictions: 0 }"),
        None,
    ] {
        let other_test =
            constructor.map_or_else(String::new, |ctor| neighbor.replace("CONSTRUCTOR", ctor));
        for after_call in [
            "let _quotient = 1 / stats.evictions;",
            "stats.record_eviction();",
            "",
        ] {
            let test = caller.replace("AFTER_CALL", after_call);
            let source = format!(
                "{owner}#[cfg(test)]\nmod tests {{\n    use super::*;\n{other_test}{test}}}\n"
            );
            let actual = finding_for(&source, GRID_DIFF, "self.evictions += 1")?;
            let caller = grid_row(&actual, "eviction_smoke")?;
            assert_eq!(caller["relation_reason"], "direct_owner_call");
            assert_eq!(caller["miss"], "no_assertion");
            if constructor.is_some() {
                assert_eq!(
                    grid_row(&actual, "one_hit_counts_one")?["miss"],
                    "no_call_path"
                );
            }
            assert_eq!(actual["oracle_strength"], "none");
            let (class, stage) = if after_call.is_empty() {
                ("reachable_unrevealed", "no")
            } else {
                ("static_unknown", "unknown")
            };
            assert_eq!(
                actual["classification"], class,
                "{constructor:?}: {after_call}"
            );
            assert_eq!(actual["ripr"]["observe"]["state"], stage);
            assert_eq!(actual["ripr"]["discriminate"]["state"], stage);
        }
    }
    Ok(())
}

fn check_field_oracle_guidance(tests: &str, evidence_prefix: &str) -> Result<(), String> {
    let source = grid_source();
    let (owner, _) = source
        .split_once("#[cfg(test)]")
        .ok_or("missing grid tests")?;
    let source = format!("{owner}#[cfg(test)]\nmod tests {{\n    use super::*;\n{tests}}}\n");
    let finding = finding_for(&source, GRID_DIFF, "self.evictions += 1")?;
    let caller = grid_row(&finding, "observes_eviction")?;
    assert_eq!(caller["relation_reason"], "direct_owner_call");
    assert_eq!(caller["miss"], "assertion_admission_unproven");
    assert_eq!(finding["oracle_strength"], "none");
    assert!(
        finding["evidence"]
            .as_array()
            .ok_or("missing evidence")?
            .iter()
            .any(|line| {
                line.as_str()
                    .is_some_and(|line| line.starts_with(evidence_prefix))
            })
    );
    let step = finding["recommended_next_step"]
        .as_str()
        .ok_or("missing next step")?;
    assert!(step.starts_with("Establish that the test is collected and enabled, that the assertion runs on its executed path"), "{step}");
    for stage in ["observe", "discriminate"] {
        let evidence = &finding["ripr"][stage];
        assert_eq!(evidence["state"], "no");
        assert!(
            evidence["summary"]
                .as_str()
                .is_some_and(|s| s.contains("rust_assertion_context_unestablished")),
            "{evidence}"
        );
    }
    assert_eq!(finding["classification"], "reachable_unrevealed");
    Ok(())
}

#[test]
fn forwarded_field_check_preserves_finding_guidance() -> Result<(), String> {
    check_field_oracle_guidance(
        r#"
    fn run_test(fun: impl FnOnce() -> u32) {
        let got = Option::unwrap_or_else(None, fun);
        assert_eq!(got, 1);
    }

    #[test]
    fn observes_eviction() {
        let mut stats = Stats::default();
        stats.record_eviction();
        run_test(|| std::convert::identity(stats.evictions));
    }
"#,
        "closure forwarded by helper: test `observes_eviction` calls helper `run_test`",
    )
}

#[test]
fn returned_field_property_preserves_finding_guidance() -> Result<(), String> {
    check_field_oracle_guidance(
        r#"
    #[quickcheck_macros::quickcheck]
    fn observes_eviction(_input: u8) -> bool {
        let mut stats = Stats::default();
        stats.record_eviction();
        stats.evictions == 1
    }
"#,
        "QuickCheck property returns its check: `observes_eviction`",
    )
}

#[test]
fn an_uncalled_grid_field_writer_keeps_no_static_path() -> Result<(), String> {
    let source = grid_source().replace("stats.record_eviction();", "stats.record_hit();");
    let actual = finding_for(&source, GRID_DIFF, "self.evictions += 1")?;
    assert_eq!(actual["ripr"]["reach"]["state"], "no");
    assert_eq!(actual["classification"], "no_static_path");
    Ok(())
}

#[test]
fn grid_caller_asserting_the_other_field_keeps_its_exact_assertion_miss() -> Result<(), String> {
    let source = grid_source().replace(
        "stats.record_eviction();",
        "stats.record_eviction();\n        assert_eq!(stats.hits, 0);",
    );
    let actual = finding_for(&source, GRID_DIFF, "self.evictions += 1")?;
    assert_eq!(actual["classification"], "weakly_exposed");
    assert_eq!(actual["oracle_strength"], "strong");
    let smoke = grid_row(&actual, "eviction_smoke")?;
    assert_eq!(smoke["relation_reason"], "direct_owner_call");
    assert_eq!(smoke["miss"], "missing_exact_assertion");
    assert_eq!(
        grid_row(&actual, "one_hit_counts_one")?["miss"],
        "no_call_path"
    );
    Ok(())
}

#[test]
fn calling_the_grid_smoke_as_a_helper_preserves_uncertain_reach() -> Result<(), String> {
    // Calling a private unit test is legal Rust. Its reference to the owner
    // is also reachable from the neighbour even though the relation stays file-only.
    let source = grid_source().replace(
        "stats.record_hit();",
        "eviction_smoke();\n        stats.record_hit();",
    );
    let actual = finding_for(&source, GRID_DIFF, "self.evictions += 1")?;
    // RIPR-SPEC-0224 (#15347): the finding's oracle summary describes the
    // headline row. The strong rows here are file neighbours that establish no
    // reach, so they keep their own grades but cannot lend the summary one.
    assert_eq!(actual["oracle_strength"], "none");
    let row = grid_row(&actual, "one_hit_counts_one")?;
    assert_eq!(row["oracle_strength"], "strong");
    assert_eq!(row["relation_reason"], "same_test_file");
    assert_eq!(row["miss"], "missing_exact_assertion");
    Ok(())
}

#[test]
fn grid_owner_field_assertion_keeps_its_credit() -> Result<(), String> {
    let source = grid_source().replace(
        "stats.record_eviction();",
        "stats.record_eviction();\n        assert_eq!(stats.evictions, 1);",
    );
    let actual = finding_for(&source, GRID_DIFF, "self.evictions += 1")?;
    assert_eq!(actual["classification"], "exposed");
    assert_eq!(actual["ripr"]["discriminate"]["state"], "yes");
    assert!(grid_row(&actual, "eviction_smoke")?["miss"].is_null());
    Ok(())
}
