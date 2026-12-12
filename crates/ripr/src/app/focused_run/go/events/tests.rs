use super::{MAX_STREAM_BYTES, validate};
use serde_json::json;

const PACKAGE: &str = "example.com/probe";
const SELECTED: &str = "TestParent/selected";

fn event(action: &str, name: &str) -> String {
    let mut event = json!({
        "Time": "2026-12-11T20:43:56.010331319-05:00",
        "Action": action,
        "Package": PACKAGE
    });
    if !name.is_empty() {
        event["Test"] = json!(name);
    }
    if matches!(action, "pass" | "fail" | "skip") {
        event["Elapsed"] = json!(0.002);
    }
    event.to_string()
}

fn stream(body: &[(&str, &str)]) -> String {
    let mut lines = vec![event("start", ""), event("run", "TestParent")];
    lines.extend(body.iter().map(|(action, test)| event(action, test)));
    lines.push(event("pass", "TestParent"));
    lines.push(event("pass", ""));
    lines.join("\n")
}

#[test]
fn parallel_children_and_interleaved_build_output_do_not_change_the_selection() {
    let good = stream(&[
        ("run", SELECTED),
        ("pause", SELECTED),
        ("pause", "TestParent"),
        ("cont", "TestParent"),
        ("cont", SELECTED),
        ("run", "TestParent/selected/a"),
        ("pause", "TestParent/selected/a"),
        ("run", "TestParent/selected/b"),
        ("pause", "TestParent/selected/b"),
        ("cont", "TestParent/selected/b"),
        ("cont", "TestParent/selected/a"),
        ("pass", "TestParent/selected/a"),
        ("pass", "TestParent/selected/b"),
        ("pass", SELECTED),
    ]);
    let build = json!({"Action":"build-output","ImportPath":"dep","Output":"warning\n"});
    let interleaved = good.replacen('\n', &format!("\n{build}\n"), 1);
    assert_eq!(validate(&interleaved, PACKAGE, SELECTED), Ok(()));
    assert!(
        validate(
            &interleaved.replace("build-output", "build-fail"),
            PACKAGE,
            SELECTED
        )
        .is_err()
    );
}

#[test]
fn a_parent_pass_does_not_supply_a_child_or_allow_other_siblings() {
    let parent = stream(&[]);
    assert_eq!(validate(&parent, PACKAGE, "TestParent"), Ok(()));
    assert!(validate(&parent, PACKAGE, SELECTED).is_err());
    let good = stream(&[("run", SELECTED), ("pass", SELECTED)]);
    assert_eq!(validate(&good, PACKAGE, SELECTED), Ok(()));
    assert!(validate(&good, "example.com/other", SELECTED).is_err());
    assert!(validate(&good, PACKAGE, "TestParent/select").is_err());
    assert!(
        validate(
            &good.replace(SELECTED, "TestParent/other"),
            PACKAGE,
            SELECTED
        )
        .is_err()
    );
    let no_parent = good.replacen(&format!("{}\n", event("run", "TestParent")), "", 1);
    assert!(validate(&no_parent, PACKAGE, SELECTED).is_err());
    let skipped_parent = good.replace(&event("pass", "TestParent"), &event("skip", "TestParent"));
    assert!(validate(&skipped_parent, PACKAGE, SELECTED).is_err());
}

#[test]
fn skipped_descendants_cannot_supply_the_only_leaf_result() {
    let skipped = [("run", SELECTED), ("skip", SELECTED)];
    assert!(validate(&stream(&skipped), PACKAGE, "TestParent").is_err());
    let mixed = stream(&[
        skipped[0],
        skipped[1],
        ("run", "TestParent/other"),
        ("pass", "TestParent/other"),
    ]);
    assert_eq!(validate(&mixed, PACKAGE, "TestParent"), Ok(()));
}

#[test]
fn incomplete_contradictory_and_nonpassing_events_are_refused() {
    for body in [
        vec![("run", SELECTED)],
        vec![("pass", SELECTED)],
        vec![("run", SELECTED), ("run", SELECTED), ("pass", SELECTED)],
        vec![("run", SELECTED), ("skip", SELECTED)],
        vec![("run", SELECTED), ("fail", SELECTED), ("pass", SELECTED)],
        vec![("run", SELECTED), ("pass", SELECTED), ("fail", SELECTED)],
        vec![("run", SELECTED), ("pass", SELECTED), ("pass", SELECTED)],
        vec![("run", SELECTED), ("pause", SELECTED), ("pass", SELECTED)],
        vec![
            ("run", SELECTED),
            ("pause", SELECTED),
            ("pause", "TestParent"),
            ("cont", SELECTED),
            ("cont", "TestParent"),
            ("pass", SELECTED),
        ],
        vec![("run", SELECTED), ("cont", SELECTED), ("pass", SELECTED)],
        vec![
            ("run", SELECTED),
            ("run", "TestParent/selected/x"),
            ("pass", SELECTED),
        ],
    ] {
        assert!(
            validate(&stream(&body), PACKAGE, SELECTED).is_err(),
            "{body:?}"
        );
    }
}

#[test]
fn timestamps_are_insufficient_for_cache_and_empty_run_detection() {
    let good = stream(&[("run", SELECTED), ("pass", SELECTED)]);
    let logged = json!({"Time":"2026-12-11T20:00:00Z","Package":PACKAGE,"Test":SELECTED,"Action":"output","Output":"checking (cached) behavior\n"});
    let pass = event("pass", SELECTED);
    assert_eq!(
        validate(
            &good.replace(&pass, &format!("{logged}\n{pass}")),
            PACKAGE,
            SELECTED
        ),
        Ok(())
    );
    let marker = event("pass", "");
    for output in [
        "ok  \texample.com/probe\t(cached)\n",
        "ok [no tests to run]\n",
        "testing: warning: no tests to run\n",
        "panic: test timed out after 1s\n",
    ] {
        let line = json!({"Time":"2026-12-11T20:00:00Z","Package":PACKAGE,"Action":"output","Output":output});
        let replay = good.replace(&marker, &format!("{line}\n{marker}"));
        assert!(validate(&replay, PACKAGE, SELECTED).is_err(), "{output}");
    }
    let spoof = json!({"Time":"2026-12-11T20:00:00Z","Package":PACKAGE,"Action":"output","Output":"=== RUN   TestParent/selected\n--- PASS: TestParent/selected (0.00s)\n"});
    let empty = stream(&[]).replace(&marker, &format!("{spoof}\n{marker}"));
    assert!(validate(&empty, PACKAGE, SELECTED).is_err());
}

#[test]
fn malformed_unframed_and_oversized_streams_are_refused() {
    let good = stream(&[("run", SELECTED), ("pass", SELECTED)]);
    for invalid in [
        String::new(),
        good.replace("2026-12-11T20:43:56.010331319-05:00", "bogus"),
        good.replace("\"Action\":", "\"Action\":\"fail\",\"Action\":"),
        good.replace("\"Elapsed\":0.002", "\"Elapsed\":-1"),
        good.replace(&event("pass", ""), ""),
        format!("{good}\n{}", event("pass", "")),
        format!("{good}\n{{"),
        " ".repeat(MAX_STREAM_BYTES + 1),
    ] {
        assert!(validate(&invalid, PACKAGE, SELECTED).is_err());
    }
}
