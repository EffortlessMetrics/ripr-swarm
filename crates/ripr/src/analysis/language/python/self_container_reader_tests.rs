#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for the recorded-container reader gate (#16010): a rewritten
//! `self.name.append(..)` or `NAME.append(..)` is observed only by a test
//! that reads the container or calls a function that reads it, not by a pin
//! on the result of the recording function.

use super::*;
use std::path::PathBuf;

/// `tick` records into `_seen` and returns an unrelated sum. `count` reads
/// the container and `total` reaches it through `count`.
const CLOCK_PY: &str = concat!(
    "class Clock:\n",
    "    def __init__(self, hours):\n",
    "        self.hours = hours\n",
    "        self._seen = []\n",
    "\n",
    "    def tick(self, n):\n",
    "        self._seen.append(n + 1)\n",
    "        return self.hours + n\n",
    "\n",
    "    def count(self):\n",
    "        return len(self._seen)\n",
    "\n",
    "    def total(self):\n",
    "        return self.count() * 2\n",
);

const RECORD_LINE: usize = 7;

/// A test that pins the result of `tick`, then runs `after`.
fn tests_then(after: &str) -> String {
    format!(
        "from src.clock import Clock\n\n\ndef test_tick():\n    c = Clock(1)\n    assert c.tick(2) == 3\n{after}"
    )
}

fn analyze(label: &str, source: &str, tests: &str) -> Result<Finding, String> {
    analyze_edit(label, source, None, tests)
}

/// Analyzes the record line of `source` as rewritten from `old_line`, or
/// from the same line with `n + 1` replaced by `n` when `old_line` is `None`.
fn analyze_edit(
    label: &str,
    source: &str,
    old_line: Option<&str>,
    tests: &str,
) -> Result<Finding, String> {
    analyze_files(label, source, RECORD_LINE, old_line, tests, &[])
}

/// Analyzes line `record_line` of `src/clock.py` = `source`, beside
/// `tests/test_clock.py` = `tests` and the `extra` files.
fn analyze_files(
    label: &str,
    source: &str,
    record_line: usize,
    old_line: Option<&str>,
    tests: &str,
    extra: &[(&str, &str)],
) -> Result<Finding, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("system time: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-python-self-container-{label}-{}-{nanos}",
        std::process::id()
    ));
    let files = [("src/clock.py", source), ("tests/test_clock.py", tests)];
    for (path, contents) in files.iter().chain(extra) {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("create_dir_all({}): {err}", parent.display()))?;
        }
        std::fs::write(&file, contents)
            .map_err(|err| format!("write({}): {err}", file.display()))?;
    }
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        scip_index_path: None,
        scip_manifest_path: None,
    };
    let new_text = source
        .lines()
        .nth(record_line - 1)
        .ok_or_else(|| "fixture has no record line".to_string())?;
    assert!(
        new_text.contains('.') && new_text.contains('('),
        "fixture record line: {new_text}"
    );
    let old_text = old_line.map_or_else(|| new_text.replace("n + 1", "n"), str::to_string);
    assert_ne!(old_text, new_text, "{label}: the edit changes nothing");
    let changed = |text: String| crate::analysis::diff::ChangedLine {
        line: record_line,
        new_side_line: record_line,
        text,
    };
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/clock.py"),
        added_lines: vec![changed(new_text.to_string())],
        removed_lines: vec![changed(old_text)],
    }];
    let result = PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let mut findings = result?.findings;
    findings.retain(|finding| finding.probe.location.line == record_line);
    match findings.len() {
        1 => Ok(findings.remove(0)),
        _ => Err(format!(
            "expected one finding on the record line: {findings:?}"
        )),
    }
}

/// The only assertion pins the result of `tick`, which does not carry the
/// container.
#[test]
fn record_no_test_reads_is_weakly_exposed() -> Result<(), String> {
    let finding = analyze("unread", CLOCK_PY, &tests_then(""))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .any(|missing| missing.contains("`self._seen`")
                && missing.contains("`count`")
                && missing.contains("`total`")
                && missing.contains("not only its size")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// A test that names the container keeps the oracle verdict: it asserts
/// the recorded values, which distinguishes `append(n)` from
/// `append(n + 1)` (#16569).
#[test]
fn record_a_test_reads_keeps_the_oracle_verdict() -> Result<(), String> {
    let finding = analyze(
        "named",
        CLOCK_PY,
        &tests_then("    assert c._seen == [3]\n"),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "named: {finding:?}");
    Ok(())
}

#[test]
fn record_assert_message_does_not_observe_private_values() -> Result<(), String> {
    let source = format!("{CLOCK_PY}\n    def latest(self):\n        return self._seen[-1:]\n");
    for (label, assertion, expected) in [
        (
            "message-reader",
            "assert c.tick(2) == 3, c.latest()",
            ExposureClass::WeaklyExposed,
        ),
        (
            "message-direct",
            "assert c.tick(2) == 3, c._seen",
            ExposureClass::WeaklyExposed,
        ),
        (
            "message-only-escape",
            "assert c.tick(2) == 3, (c, c.latest())",
            ExposureClass::WeaklyExposed,
        ),
        (
            "message-only-dynamic",
            "assert c.tick(2) == 3, getattr(c, '_seen')",
            ExposureClass::WeaklyExposed,
        ),
        (
            "caught-message",
            "assert c.tick(2) == 3\n    try:\n        assert False, c.latest()\n    except AssertionError as exc:\n        assert exc.args == ([3],)",
            ExposureClass::Exposed,
        ),
        (
            "message-and-value",
            "assert c.tick(2) == 3, c.latest()\n    assert c.latest() == [3], 'value'",
            ExposureClass::Exposed,
        ),
    ] {
        let test = tests_then("").replace("assert c.tick(2) == 3", assertion);
        let finding = analyze(label, &source, &test)?;
        assert_eq!(finding.class, expected, "{label}: {finding:?}");
    }
    Ok(())
}

#[test]
fn record_reader_name_in_discarded_string_is_not_an_observation() -> Result<(), String> {
    let source = format!("{CLOCK_PY}\n    def latest(self):\n        return self._seen[-1:]\n");
    for (label, after, expected) in [
        (
            "reader-name",
            "    'latest'\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "container-name",
            "    '_seen'\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "literal-and-read",
            "    'latest'; assert c.latest() == [3]\n",
            ExposureClass::Exposed,
        ),
        (
            "formatted-read",
            "    f'{(observed := c.latest())}'\n    assert observed == [3]\n",
            ExposureClass::Exposed,
        ),
        (
            "dynamic-read",
            "    assert getattr(c, 'latest')() == [3]\n",
            ExposureClass::Exposed,
        ),
    ] {
        let finding = analyze(label, &source, &tests_then(after))?;
        assert_eq!(finding.class, expected, "{label}: {finding:?}");
    }
    Ok(())
}

#[test]
fn discarded_private_slice_reader_has_no_value_pin() -> Result<(), String> {
    let source = format!("{CLOCK_PY}\n    def latest(self):\n        return self._seen[-1:]\n");
    let finding = analyze("discarded-slice", &source, &tests_then("    c.latest()\n"))?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .any(|reason| reason.contains("discards its return"))
    );
    for (label, test) in [
        ("asserted", "    assert c.latest() == [3]\n"),
        (
            "discarded-and-asserted",
            "    c.latest()\n    assert c.latest() == [3]\n",
        ),
        ("bound", "    value = c.latest()\n    assert value == [3]\n"),
    ] {
        let finding = analyze(label, &source, &tests_then(test))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    let side_effect = source.replace(
        "return self._seen[-1:]",
        "assert self._seen[-1:] == [3]\n        return self._seen[-1:]",
    );
    let finding = analyze(
        "asserting-reader",
        &side_effect,
        &tests_then("    c.latest()\n"),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn first_element_of_a_preseeded_list_does_not_pin_the_appended_value() -> Result<(), String> {
    let seeded = CLOCK_PY.replace("self._seen = []", "self._seen = [17]");
    let finding = analyze(
        "seeded-first",
        &seeded,
        &tests_then("    assert c._seen[0] == 17\n"),
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .any(|reason| reason.contains("appended value reaches index zero"))
    );
    for (label, source, after) in [
        (
            "seeded-last",
            seeded.as_str(),
            "    assert c._seen[-1] == 3\n",
        ),
        (
            "seeded-both",
            seeded.as_str(),
            "    assert c._seen[0] == 17\n    assert c._seen == [17, 3]\n",
        ),
        ("empty-first", CLOCK_PY, "    assert c._seen[0] == 3\n"),
    ] {
        let finding = analyze(label, source, &tests_then(after))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// `count` and `total` project only the container's size. The edit appends
/// one value either way, so a size-only assertion passes on the old and the
/// new code and must not read `exposed` for the value change (#16569).
#[test]
fn record_size_only_readers_do_not_confirm_a_value_edit() -> Result<(), String> {
    for (label, after) in [
        ("reader", "    assert c.count() == 1\n"),
        ("caller", "    assert c.total() == 2\n"),
    ] {
        let finding = analyze(label, CLOCK_PY, &tests_then(after))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {finding:?}"
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| missing.contains("`self._seen`")
                    && missing.contains("not only its size")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A size assertion does discriminate an edit that changes how many values
/// are recorded: replacing a two-item `extend` with a one-item `append`
/// moves `count` from 2 to 1, so the reader keeps the verdict (#16569).
#[test]
fn record_size_reader_confirms_a_cardinality_edit() -> Result<(), String> {
    let finding = analyze_edit(
        "cardinality",
        CLOCK_PY,
        Some("        self._seen.extend([n, n + 1])"),
        &tests_then("    assert c.count() == 1\n"),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// `add` may collapse distinct values. These two calls leave the old set
/// at size 2 and the new set at size 1, so `count` separates the edit.
/// Subtraction keeps both arguments inside the inert-argument envelope.
#[test]
fn record_size_reader_confirms_a_set_collision() -> Result<(), String> {
    let source = CLOCK_PY
        .replace("self._seen = []", "self._seen = set()")
        .replace("self._seen.append(n + 1)", "self._seen.add(n - n)");
    let tests = concat!(
        "from src.clock import Clock\n\n\ndef test_tick():\n",
        "    c = Clock(1)\n",
        "    assert c.tick(1) == 2\n",
        "    assert c.tick(3) == 4\n",
        "    assert c.count() == 1\n",
    );
    let finding = analyze_edit(
        "set-collision",
        &source,
        Some("        self._seen.add(n)"),
        tests,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// The list has one item either way, but `str([9])` has length 3 and
/// `str([10])` has length 4. Only a direct `len(container)` is size-only.
#[test]
fn record_derived_len_reader_confirms_a_value_edit() -> Result<(), String> {
    let source = CLOCK_PY.replace("len(self._seen)", "len(str(self._seen))");
    let tests = concat!(
        "from src.clock import Clock\n\n\ndef test_tick():\n",
        "    c = Clock(1)\n",
        "    assert c.tick(9) == 10\n",
        "    assert c.count() == 4\n",
    );
    let finding = analyze("derived-len", &source, tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// A same-spelled `len` can return the recorded value instead of its size.
/// The module definition, parameter default and wildcard import all make
/// `count() == 3` distinguish the old `[2]` from the new `[3]`.
#[test]
fn record_shadowed_len_reader_confirms_a_value_edit() -> Result<(), String> {
    let module = format!("{CLOCK_PY}\ndef len(values):\n    return values[0]\n");
    let parameter = format!(
        "def first_value(values):\n    return values[0]\n\n{}",
        CLOCK_PY.replace("def count(self):", "def count(self, len=first_value):")
    );
    let wildcard = format!("from src.projection import *\n{CLOCK_PY}");
    for (label, source, line, extra) in [
        ("module-len", module.as_str(), RECORD_LINE, false),
        ("parameter-len", parameter.as_str(), RECORD_LINE + 3, false),
        ("wildcard-len", wildcard.as_str(), RECORD_LINE + 1, true),
    ] {
        let extra_files = [(
            "src/projection.py",
            "def len(values):\n    return values[0]\n",
        )];
        let extra_files = if extra { &extra_files[..] } else { &[] };
        let finding = analyze_files(
            label,
            source,
            line,
            None,
            &tests_then("    assert c.count() == 3\n"),
            extra_files,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
        let unread = analyze_files(label, source, line, None, &tests_then(""), extra_files)?;
        assert_eq!(
            unread.class,
            ExposureClass::WeaklyExposed,
            "{label} unread: {unread:?}"
        );
    }
    Ok(())
}

/// Shapes whose readers cannot be listed from the file keep the existing
/// verdict. Each rewrites one line of the fixture.
#[test]
fn unreadable_shapes_keep_the_oracle_verdict() -> Result<(), String> {
    for (label, from, to) in [
        ("base", "class Clock:", "class Clock(Base):"),
        ("return-self", "return self.hours + n", "return self"),
        ("aliased-seed", "self._seen = []", "self._seen = hours"),
        (
            "owner-reads",
            "return self.hours + n",
            "return self.hours + len(self._seen)",
        ),
        (
            "owner-calls-reader",
            "return self.hours + n",
            "return self.hours + self.count()",
        ),
        ("dunder-reader", "def count(self):", "def __len__(self):"),
    ] {
        assert!(CLOCK_PY.contains(from), "{label}: fixture has no `{from}`");
        let source = CLOCK_PY.replace(from, to);
        let finding = analyze(label, &source, &tests_then(""))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// `class Clock(object):` has no base that could read the container.
#[test]
fn object_base_is_still_read() -> Result<(), String> {
    let source = CLOCK_PY.replace("class Clock:", "class Clock(object):");
    let finding = analyze("object-base", &source, &tests_then(""))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

/// Shapes in the related test that may read the container without naming it
/// keep the oracle verdict: attributes read by name, the instance handed to
/// a function from another module, a helper method of the test class, and a
/// module-level reader imported under another name.
#[test]
fn test_side_hidden_reads_keep_the_oracle_verdict() -> Result<(), String> {
    let by_name = analyze(
        "vars",
        CLOCK_PY,
        &tests_then("    assert [3] in vars(c).values()\n"),
    )?;
    assert_eq!(by_name.class, ExposureClass::Exposed, "vars: {by_name:?}");

    for (label, after) in [
        ("handed", "    assert dump(c) == [3]\n"),
        ("handed-in-list", "    assert dump([c][0]) == [3]\n"),
        ("rebound", "    other = c\n    assert dump(other) == [3]\n"),
        (
            "loop",
            "    for item in [c]:\n        assert dump(item) == [3]\n",
        ),
    ] {
        let escaped = analyze(label, CLOCK_PY, &tests_then(after))?;
        assert_eq!(
            escaped.class,
            ExposureClass::Exposed,
            "{label}: {escaped:?}"
        );
    }

    let helper = analyze(
        "helper-method",
        CLOCK_PY,
        "import unittest\n\nfrom src.clock import Clock\n\n\nclass TestClock(unittest.TestCase):\n    def recorded(self, clock):\n        return clock.count()\n\n    def test_tick(self):\n        c = Clock(1)\n        self.assertEqual(c.tick(2), 3)\n        self.assertEqual(self.recorded(c), 1)\n",
    )?;
    assert_eq!(
        helper.class,
        ExposureClass::Exposed,
        "helper-method: {helper:?}"
    );

    let source = format!("{CLOCK_PY}\n\ndef read_seen(clock):\n    return list(clock._seen)\n");
    let tests = "from src.clock import Clock\nfrom src.clock import read_seen as snapshot\n\n\ndef test_tick():\n    c = Clock(1)\n    assert c.tick(2) == 3\n    assert snapshot(c) == [3]\n";
    let aliased = analyze("aliased-reader", &source, tests)?;
    assert_eq!(
        aliased.class,
        ExposureClass::Exposed,
        "aliased-reader: {aliased:?}"
    );
    Ok(())
}

/// A recorded argument that calls can change other state the result
/// carries, so the edit is not confined to the container. An iterating
/// mutator (`extend`) consumes an iterator the method may still return.
#[test]
fn calling_argument_keeps_the_oracle_verdict() -> Result<(), String> {
    let source = CLOCK_PY.replace("self._seen.append(n + 1)", "self._seen.append(abs(n + 1))");
    let finding = analyze_edit(
        "calling-argument",
        &source,
        Some("        self._seen.append(abs(n))"),
        &tests_then(""),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");

    let source = CLOCK_PY.replace(
        "    def tick(self, n):\n        self._seen.append(n + 1)\n        return self.hours + n\n",
        "    def tick(self, n, m):\n        self._seen.extend(m)\n        return list(m)\n",
    );
    assert_ne!(source, CLOCK_PY, "consumed-iterator rewrite did not apply");
    let tests = "from src.clock import Clock\n\n\ndef test_tick():\n    assert Clock(1).tick(iter([1]), iter([2])) == []\n";
    let consumed = analyze_edit(
        "consumed-iterator",
        &source,
        Some("        self._seen.extend(n)"),
        tests,
    )?;
    assert_eq!(
        consumed.class,
        ExposureClass::Exposed,
        "consumed-iterator: {consumed:?}"
    );
    Ok(())
}

/// A labelled source, test file and extra files that must keep the verdict.
type HiddenReadCase<'a> = (&'a str, String, String, Vec<(&'a str, &'a str)>);

/// `CLOCK_PY` with the public container `self.seen`.
fn public_clock() -> String {
    CLOCK_PY.replace("_seen", "seen")
}

/// A public container is read by any holder of the instance, so it reads as
/// unobserved only when nothing outside the file can hold one: no method
/// hands `self` on and no other module imports this one.
#[test]
fn public_attribute_record_no_test_reads_is_weakly_exposed() -> Result<(), String> {
    for (label, tests) in [
        ("public-local", tests_then("")),
        (
            "public-chained",
            "from src.clock import Clock\n\n\ndef test_tick():\n    assert Clock(1).tick(2) == 3\n"
                .to_string(),
        ),
    ] {
        let finding = analyze(label, &public_clock(), &tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {finding:?}"
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| missing.contains("`self.seen`") && missing.contains("`count`")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Reads of a public container from outside the file or the related test
/// keep the oracle verdict: another test reading the attribute or calling a
/// reader, another production module importing this one, a helper module
/// beside the tests, a method handing `self` on, a module-level instance an
/// importer could reach, and a conftest fixture.
#[test]
fn public_attribute_hidden_reads_keep_the_oracle_verdict() -> Result<(), String> {
    let other_test = format!(
        "{}\n\ndef test_seen():\n    c = Clock(1)\n    c.tick(2)\n    assert c.seen == [3]\n",
        tests_then("")
    );
    let other_reader = format!(
        "{}\n\ndef test_count():\n    c = Clock(1)\n    assert c.count() == 0\n",
        tests_then("")
    );
    let importer =
        "from src.clock import Clock\n\n\ndef history(clock: Clock):\n    return clock.seen\n";
    let conftest = "import pytest\n\n\n@pytest.fixture\ndef clock():\n    return None\n";
    let helper = "from src.clock import Clock\nCLOCK = Clock(1)\n\n\ndef recorded():\n    return list(CLOCK.seen)\n";
    let uses_helper = format!(
        "{}    assert recorded() == []\n",
        tests_then("").replace(
            "from src.clock import Clock\n",
            "from src.clock import Clock\nfrom tests.helpers import recorded\n",
        )
    );
    let cases: [HiddenReadCase<'_>; 7] = [
        (
            "module-instance",
            format!("{}\n\nCLOCK = Clock(1)\n", public_clock()),
            tests_then(""),
            Vec::new(),
        ),
        (
            "test-helper-module",
            public_clock(),
            uses_helper,
            vec![("tests/helpers.py", helper)],
        ),
        ("other-test-reads", public_clock(), other_test, Vec::new()),
        (
            "other-test-calls-reader",
            public_clock(),
            other_reader,
            Vec::new(),
        ),
        (
            "importer",
            public_clock(),
            tests_then(""),
            vec![("src/report.py", importer)],
        ),
        (
            "hands-self-on",
            format!(
                "{}\n    def me(self):\n        return self\n",
                public_clock()
            ),
            tests_then(""),
            Vec::new(),
        ),
        (
            "conftest",
            public_clock(),
            tests_then(""),
            vec![("tests/conftest.py", conftest)],
        ),
    ];
    for (label, source, tests, extra) in cases {
        let finding = analyze_files(label, &source, RECORD_LINE, None, &tests, &extra)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn public_reader_credit_requires_an_evaluated_operand() -> Result<(), String> {
    let source = CLOCK_PY.replace("_seen", "seen");
    for (label, assertion, expected) in [
        (
            "public-message",
            "assert c.tick(2) == 3, c.seen",
            ExposureClass::WeaklyExposed,
        ),
        (
            "public-string",
            "assert c.tick(2) == 3\n    'seen'",
            ExposureClass::WeaklyExposed,
        ),
        (
            "public-value",
            "assert c.tick(2) == 3, c.seen\n    assert c.seen == [3]",
            ExposureClass::Exposed,
        ),
        (
            "public-caught",
            "assert c.tick(2) == 3\n    try:\n        assert False, c.seen\n    except AssertionError as exc:\n        assert '[3]' in str(exc)",
            ExposureClass::Exposed,
        ),
    ] {
        let test = tests_then("").replace("assert c.tick(2) == 3", assertion);
        let finding = analyze(label, &source, &test)?;
        assert_eq!(finding.class, expected, "{label}: {finding:?}");
    }
    Ok(())
}

/// `tick` records into the module container `LOG`; `dump` reads it.
const MODULE_PY: &str = concat!(
    "LOG = []\n",
    "\n",
    "\n",
    "def tick(hours, n):\n",
    "    LOG.append(n + 1)\n",
    "    return hours + n\n",
    "\n",
    "\n",
    "def dump():\n",
    "    return list(LOG)\n",
);

const MODULE_RECORD_LINE: usize = 5;

const MODULE_TESTS: &str =
    "from src.clock import tick\n\n\ndef test_tick():\n    assert tick(1, 2) == 3\n";

fn analyze_module(
    label: &str,
    source: &str,
    tests: &str,
    extra: &[(&str, &str)],
) -> Result<Finding, String> {
    analyze_files(label, source, MODULE_RECORD_LINE, None, tests, extra)
}

/// A module container no test reads, through no reader and no import of
/// the module from elsewhere, reads as unobserved by a result pin. The
/// single-underscore spelling is not trusted to be file-local.
#[test]
fn module_container_record_no_test_reads_is_weakly_exposed() -> Result<(), String> {
    let colocated =
        "from src.clock import tick\n\n\ndef test_smoke():\n    assert tick(0, 0) == 0\n";
    for (label, source, extra) in [
        ("module", MODULE_PY.to_string(), Vec::new()),
        (
            "module-private",
            MODULE_PY.replace("LOG", "_REGISTRY"),
            Vec::new(),
        ),
        // A test inside the production package imports production code,
        // not a test helper.
        (
            "module-colocated-test",
            MODULE_PY.to_string(),
            vec![("src/tests/test_smoke.py", colocated)],
        ),
    ] {
        let finding = analyze_module(label, &source, MODULE_TESTS, &extra)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {finding:?}"
        );
        let container = if label != "module-private" {
            "`LOG`"
        } else {
            "`_REGISTRY`"
        };
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| missing.contains(container)
                    && missing.contains("`dump`")
                    && missing.contains("not only its size")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Module-container shapes with a reader the gate cannot rule out keep the
/// oracle verdict, including a helper module beside the tests, another
/// production module reaching the container through `import src`,
/// `sys.modules` or an import inside a function the owner calls, a reader
/// the test hands the owner as an argument, and a reader run by a `def`
/// header default.
#[test]
fn module_container_hidden_reads_keep_the_oracle_verdict() -> Result<(), String> {
    let other_test = format!(
        "{}\n\ndef test_dump():\n    assert dump() == []\n",
        MODULE_TESTS.replace("import tick", "import dump, tick")
    );
    let importer = "from src.clock import LOG\n\n\ndef summary():\n    return list(LOG)\n";
    let conftest = "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef log():\n    yield\n";
    let helper = "from src.clock import LOG\n\n\ndef recorded():\n    return list(LOG)\n";
    let uses_helper = "from src.clock import tick\nfrom tests.helpers import recorded\n\n\ndef test_tick():\n    assert tick(1, 2) == 3\n    assert recorded() == [3]\n";
    let uses_extra = "from src.clock import tick\nfrom src.extra import recorded\n\n\ndef test_tick():\n    assert tick(1, 2) == 3\n    assert recorded() == [3]\n";
    let package_import = "import src\n\n\ndef recorded():\n    return list(src.clock.LOG)\n";
    let by_string =
        "import sys\n\n\ndef recorded():\n    return list(sys.modules[\"src.clock\"].LOG)\n";
    let helper_test = "from tests.helpers import recorded\n\n\ndef test_recorded():\n    assert recorded() == []\n";
    let nested_helper_test = "from pkg.tests.helpers import recorded\n\n\ndef test_recorded():\n    assert recorded() == []\n";
    let qa_helper_test =
        "from qa.helpers import recorded\n\n\ndef test_recorded():\n    assert recorded() == []\n";
    let lazy_reader = "def snapshot():\n    from src.clock import LOG\n\n    return list(LOG)\n";
    let passes_reader = "from src.clock import tick\n\n\ndef snapshot():\n    from src.clock import LOG\n\n    return list(LOG)\n\n\ndef test_tick():\n    assert tick(1, 2, snapshot) == [3]\n";
    let cases: [HiddenReadCase<'_>; 18] = [
        (
            "owner-calls-parameter",
            MODULE_PY
                .replace("def tick(hours, n):", "def tick(hours, n, sink):")
                .replace("return hours + n", "return sink()"),
            passes_reader.to_string(),
            Vec::new(),
        ),
        (
            "owner-calls-lazy-importer",
            format!(
                "{}\n\nfrom src import report\n",
                MODULE_PY.replace("return hours + n", "return report.snapshot()")
            ),
            MODULE_TESTS.to_string(),
            vec![("src/report.py", lazy_reader)],
        ),
        (
            "header-default-reads",
            format!("{MODULE_PY}\n\ndef initial(values=dump()):\n    return values\n"),
            MODULE_TESTS.to_string(),
            Vec::new(),
        ),
        (
            "src-layout-test-helper",
            MODULE_PY.to_string(),
            MODULE_TESTS.to_string(),
            vec![
                ("src/pkg/tests/helpers.py", helper),
                ("src/pkg/tests/test_other.py", nested_helper_test),
            ],
        ),
        (
            "test-dir-helper",
            MODULE_PY.to_string(),
            MODULE_TESTS.to_string(),
            vec![
                // Not a test path, so it is production code; it reaches the
                // module by string, which no import fact names.
                ("qa/helpers.py", by_string),
                ("qa/test_other.py", qa_helper_test),
            ],
        ),
        (
            "test-helper-module",
            MODULE_PY.to_string(),
            uses_helper.to_string(),
            vec![("tests/helpers.py", helper)],
        ),
        (
            "package-import",
            MODULE_PY.to_string(),
            MODULE_TESTS.to_string(),
            vec![("src/extra.py", package_import)],
        ),
        (
            "sys-modules",
            MODULE_PY.to_string(),
            uses_extra.to_string(),
            vec![("src/extra.py", by_string)],
        ),
        (
            "unrelated-test-helper",
            MODULE_PY.to_string(),
            MODULE_TESTS.to_string(),
            vec![
                ("tests/helpers.py", helper),
                ("tests/test_other.py", helper_test),
            ],
        ),
        (
            "other-test-calls-reader",
            MODULE_PY.to_string(),
            other_test,
            Vec::new(),
        ),
        (
            "test-imports-container",
            MODULE_PY.to_string(),
            MODULE_TESTS.replace("import tick", "import LOG, tick"),
            Vec::new(),
        ),
        (
            "test-imports-module",
            MODULE_PY.to_string(),
            "import src.clock as clock\n\n\ndef test_tick():\n    assert clock.tick(1, 2) == 3\n"
                .to_string(),
            Vec::new(),
        ),
        (
            "importer",
            MODULE_PY.to_string(),
            MODULE_TESTS.to_string(),
            vec![("src/report.py", importer)],
        ),
        (
            "conftest",
            MODULE_PY.to_string(),
            MODULE_TESTS.to_string(),
            vec![("tests/conftest.py", conftest)],
        ),
        (
            "import-time-call",
            format!("{MODULE_PY}\n\ntick(0, 5)\n"),
            MODULE_TESTS.to_string(),
            Vec::new(),
        ),
        (
            "reseeded",
            format!("{MODULE_PY}\n\nLOG = list()\n"),
            MODULE_TESTS.to_string(),
            Vec::new(),
        ),
        (
            "aliased-seed",
            format!(
                "SHARED = []\n{}",
                MODULE_PY.replace("LOG = []\n", "LOG = SHARED\n")
            ),
            MODULE_TESTS.to_string(),
            Vec::new(),
        ),
        (
            "owner-calls-reader",
            MODULE_PY.replace("return hours + n", "return hours + len(dump())"),
            MODULE_TESTS.to_string(),
            Vec::new(),
        ),
    ];
    for (label, source, tests, extra) in cases {
        let record_line = if label == "aliased-seed" {
            MODULE_RECORD_LINE + 1
        } else {
            MODULE_RECORD_LINE
        };
        let finding = analyze_files(label, &source, record_line, None, &tests, &extra)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// Edits whose result a pin can observe keep the oracle verdict: a removed
/// division or subscript that could raise, and an `extend` rewritten to
/// `append` that no longer consumes an iterator the owner returns.
#[test]
fn observable_argument_edits_keep_the_oracle_verdict() -> Result<(), String> {
    let consuming = MODULE_PY
        .replace("LOG.append(n + 1)", "LOG.append(n)")
        .replace("return hours + n", "return list(n)");
    let cases = [
        (
            "removed-division",
            MODULE_PY.replace("n + 1", "n"),
            "    LOG.append(10 // n)",
        ),
        (
            "removed-modulo",
            MODULE_PY.replace("n + 1", "n"),
            "    LOG.append(10 % n)",
        ),
        (
            "removed-subscript",
            MODULE_PY.replace("n + 1", "n"),
            "    LOG.append(TABLE[n])",
        ),
        ("extend-to-append", consuming, "    LOG.extend(n)"),
    ];
    for (label, source, old_line) in cases {
        let finding = analyze_files(
            label,
            &source,
            MODULE_RECORD_LINE,
            Some(old_line),
            MODULE_TESTS,
            &[],
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn private_reader_on_an_independent_clock_does_not_observe_the_modified_clock() -> Result<(), String>
{
    let source = format!("{CLOCK_PY}\n    def latest(self):\n        return self._seen[-1:]\n");
    let separate = tests_then("    other = Clock(1)\n    assert other.latest() == []\n");
    let finding = analyze("different-clock", &source, &separate)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .missing
            .iter()
            .any(|s| s.contains("separately constructed instance"))
    );
    let shared = format!(
        "{}\nshared = []\ndef list():\n    return shared\n",
        source.replace("self._seen = []", "self._seen = list()")
    );
    let shared_test = separate.replace("other.latest() == []", "other.latest() == [3]");
    assert_eq!(
        analyze("shared-factory", &shared, &shared_test)?.class,
        ExposureClass::Exposed
    );
    for (label, test) in [
        ("same-clock", tests_then("    assert c.latest() == [3]\n")),
        (
            "alias-of-clock",
            tests_then("    other = c\n    assert other.latest() == [3]\n"),
        ),
        (
            "both-clocks",
            format!("{separate}    assert c.latest() == [3]\n"),
        ),
    ] {
        let finding = analyze(label, &source, &test)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn appended_row_reader_distinguishes_only_a_changed_slot() -> Result<(), String> {
    let pair = CLOCK_PY.replace("append(n + 1)", "append([n, n + 1])");
    for (label, projection, expected, class) in [
        (
            "first",
            "return self._seen[-1][0]",
            2,
            ExposureClass::StaticUnknown,
        ),
        (
            "negative-first",
            "return self._seen[-1][-2]",
            2,
            ExposureClass::StaticUnknown,
        ),
        (
            "last",
            "return self._seen[-1][-1]",
            3,
            ExposureClass::Exposed,
        ),
        (
            "second",
            "return self._seen[-1][1]",
            3,
            ExposureClass::Exposed,
        ),
        (
            "local-first",
            "idx = 0\n        return self._seen[-1][idx]",
            2,
            ExposureClass::StaticUnknown,
        ),
        (
            "local-second",
            "idx = 1\n        return self._seen[-1][idx]",
            3,
            ExposureClass::Exposed,
        ),
    ] {
        let source = format!("{pair}\n    def part(self):\n        {projection}\n");
        let test = tests_then(&format!("    assert c.part() == {expected}\n"));
        let finding = analyze(label, &source, &test)?;
        assert_eq!(finding.class, class, "{label}: {finding:?}");
    }
    for slice in [":", "1:"] {
        let source =
            format!("{pair}\n    def part(self):\n        return self._seen[-1][{slice}]\n");
        let expected = if slice == ":" { "[2, 3]" } else { "[3]" };
        let test = tests_then(&format!("    assert c.part() == {expected}\n"));
        assert_eq!(
            analyze("changed-row-slice", &source, &test)?.class,
            ExposureClass::Exposed
        );
    }
    let strings = format!(
        "{}\n    def part(self):\n        return self._seen[-1][0]\n",
        CLOCK_PY.replace("append(n + 1)", "append(['range: 2', 1])")
    );
    let read_string = tests_then("    assert c.part() == 'range: 2'\n");
    assert_eq!(
        analyze_edit(
            "string-is-data",
            &strings,
            Some("        self._seen.append(['range: 1', 0])"),
            &read_string
        )?
        .class,
        ExposureClass::Exposed
    );
    let two_slots = format!(
        "{pair}\n    def part(self):\n        return self._seen[-1][0]\n\n    def changed_part(self):\n        return self._seen[-1][1]\n"
    );
    let test = tests_then("    assert c.part() == 2\n    assert c.changed_part() == 3\n");
    assert_eq!(
        analyze("both-slots", &two_slots, &test)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn private_slice_assertion_must_observe_a_value() -> Result<(), String> {
    let source = format!("{CLOCK_PY}\n    def latest(self):\n        return self._seen[-1:]\n");
    for (label, assertion, class) in [
        ("truthy", "assert c.latest()", ExposureClass::StaticUnknown),
        (
            "present",
            "assert c.latest() is not None",
            ExposureClass::StaticUnknown,
        ),
        (
            "size",
            "assert len(c.latest()) == 1",
            ExposureClass::StaticUnknown,
        ),
        (
            "same-read",
            "assert c.latest() == c.latest()",
            ExposureClass::StaticUnknown,
        ),
        (
            "contents",
            "assert c.latest() == [3]",
            ExposureClass::Exposed,
        ),
        (
            "element",
            "assert c.latest()[0] == 3",
            ExposureClass::Exposed,
        ),
        (
            "combined",
            "assert c.latest() and c.latest()[0] == 3",
            ExposureClass::Exposed,
        ),
        (
            "two-assertions",
            "assert c.latest()\n    assert c.latest() != [2]",
            ExposureClass::Exposed,
        ),
    ] {
        let test = tests_then(&format!("    {assertion}\n"));
        assert_eq!(analyze(label, &source, &test)?.class, class, "{label}");
    }
    let test = tests_then("    assert len(c.latest()) == 3\n").replace(
        "def test_tick",
        "def len(values):\n    return values[0]\n\n\ndef test_tick",
    );
    assert_eq!(
        analyze("shadowed-len", &source, &test)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}
