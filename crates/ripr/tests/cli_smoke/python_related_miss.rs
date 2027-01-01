//! #5496, RIPR-SPEC-0224: compare the binary's Python row evidence across
//! projections. The test source is input to static analysis only.

use super::{assert_success, run_command};
use serde_json::Value;
use std::{error::Error, fs, path::Path};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
const SCORE: &str = "def score(value):\n    return 8\n";
const WEAK: &str = "def test_weak():\n    assert score(1)\n";
const EXACT: &str = "def test_exact():\n    assert score(0) == 8\n";

fn run(root: &Path, subcommand: &str, options: &[&str]) -> Result<String> {
    let mut args = vec![subcommand, "--root", ".", "--diff", "change.diff"];
    args.extend_from_slice(options);
    let output = run_command(env!("CARGO_BIN_EXE_ripr"), Some(root), &args)?;
    assert_success(&output);
    Ok(String::from_utf8(output.stdout)?)
}

fn check(
    root: &Path,
    source: &str,
    before: &str,
    after: &str,
    tests: &str,
    class: &str,
) -> Result<Value> {
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("tests"))?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )?;
    fs::write(root.join("src/subject.py"), source)?;
    fs::write(root.join("tests/test_subject.py"), tests)?;
    let line = source
        .lines()
        .position(|line| line == after)
        .ok_or("missing changed line")?
        + 1;
    fs::write(
        root.join("change.diff"),
        format!(
            "diff --git a/src/subject.py b/src/subject.py\n--- a/src/subject.py\n+++ b/src/subject.py\n@@ -{line} +{line} @@\n-{before}\n+{after}\n"
        ),
    )?;
    let doc: Value = serde_json::from_str(&run(root, "check", &["--format", "json"])?)?;
    let [finding] = doc["findings"]
        .as_array()
        .ok_or("missing findings")?
        .as_slice()
    else {
        return Err(format!("expected one {class} finding for {tests}").into());
    };
    assert_eq!(finding["classification"], class, "{tests}");
    Ok(finding.clone())
}

fn score(root: &Path, tests: &str, class: &str) -> Result<Value> {
    check(
        root,
        SCORE,
        "    return 7",
        "    return 8",
        &format!("from src.subject import score\n{tests}"),
        class,
    )
}

fn rows(finding: &Value) -> Result<&[Value]> {
    Ok(finding["related_tests"]
        .as_array()
        .ok_or("missing related tests")?)
}

// Use the same selector and patch throughout. Compare each printed reason
// with its own JSON row, including rows that must have no explanation.
fn check_projections(root: &Path, finding: &Value) -> Result {
    let id = finding["id"].as_str().ok_or("missing finding id")?;
    let context: Value = serde_json::from_str(&run(root, "context", &["--at", id])?)?;
    assert_eq!(context["related_tests"], finding["related_tests"]);
    let human = run(root, "check", &["--format", "human"])?;
    let line = human
        .lines()
        .find(|s| s.trim_start().starts_with("Related test"))
        .ok_or("missing human test headline")?;
    let selected = rows(finding)?
        .iter()
        .find(|r| r["name"].as_str().is_some_and(|name| line.contains(name)))
        .ok_or_else(|| format!("unknown digest row: {line}"))?;
    if let Some(why) = selected["why"].as_str() {
        assert!(line.contains(why), "{line}");
    }
    let explanation = run(root, "explain", &["--format", "agent", id])?;
    assert!(
        explanation.lines().any(|line| line.starts_with("t1=")),
        "{explanation}"
    );
    for compact in [run(root, "check", &["--format", "agent"])?, explanation] {
        for line in compact.lines().filter(|line| line.starts_with("t1=")) {
            let selected = rows(finding)?
                .iter()
                .find(|r| {
                    r["name"]
                        .as_str()
                        .is_some_and(|name| line.contains(&format!(" {name} ")))
                })
                .ok_or_else(|| format!("unknown compact row: {line}"))?;
            assert_eq!(
                line.split_once(" miss=").map(|(_, value)| value),
                selected["miss"].as_str(),
                "{line}"
            );
        }
    }
    for text in [
        run(root, "check", &["--format", "human-full"])?,
        run(root, "explain", &[id])?,
    ] {
        for row in rows(finding)? {
            let name = row["name"].as_str().ok_or("missing test name")?;
            let line = text
                .lines()
                .find(|line| {
                    line.trim_start().starts_with("- related test ")
                        && line.contains(&format!(" {name} uses "))
                })
                .ok_or_else(|| format!("missing {name} in {text}"))?;
            if let Some(oracle) = row["oracle"].as_str().filter(|s| !s.is_empty()) {
                assert!(line.contains(oracle), "{line}");
            }
            match row["why"].as_str() {
                Some(why) => assert!(line.ends_with(why), "{line}"),
                None => assert!(
                    !line.contains("; misses:") && !line.contains("; unconfirmed:"),
                    "{line}"
                ),
            }
        }
    }
    Ok(())
}

#[test]
fn python_row_misses_follow_each_test_across_discovery_orders() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let heuristic = "def test_score_is_importable():\n    assert callable(score)\n";
    let bare = "def test_none():\n    score(1)\n";
    let mock =
        "def test_mock():\n    cb = Mock()\n    score(cb)\n    cb.assert_called_once_with(1)\n";
    for tests in [[WEAK, heuristic, bare, mock], [mock, bare, heuristic, WEAK]] {
        let finding = score(root, &tests.concat(), "weakly_exposed")?;
        assert_eq!(finding["related_tests_total"], 4);
        let actual = rows(&finding)?
            .iter()
            .map(|r| (r["name"].as_str(), r["miss"].as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            [
                (Some("test_mock"), None),
                (Some("test_weak"), Some("weak_assertion")),
                (Some("test_none"), Some("no_assertion")),
                (Some("test_score_is_importable"), Some("no_call_path")),
            ]
        );
        assert!(rows(&finding)?[0]["why"].is_null());
        assert!(
            finding["python_repair_card"]["current_test_evidence"]
                .as_str()
                .is_some_and(
                    |s| s.contains("test_mock") && s.contains("cb.assert_called_once_with(1)")
                )
        );
        check_projections(root, &finding)?;
    }
    let exposed = score(root, &[WEAK, heuristic, bare, EXACT].concat(), "exposed")?;
    assert_eq!(rows(&exposed)?.len(), 4);
    assert!(
        rows(&exposed)?
            .iter()
            .all(|r| r["miss"].is_null() && r["why"].is_null())
    );
    check_projections(root, &exposed)
}

#[test]
fn python_relevant_oracle_survives_a_stronger_orthogonal_assertion() -> Result {
    let dir = tempfile::tempdir()?;
    let normal = "    assert score(1)\n";
    let exception = "    with pytest.raises(ValueError):\n        int(\"missing\")\n";
    for body in [[normal, exception], [exception, normal]] {
        let tests = format!("import pytest\ndef test_mixed():\n{}", body.concat());
        let finding = score(dir.path(), &tests, "weakly_exposed")?;
        let [row] = rows(&finding)? else {
            return Err("expected one multi-assertion row".into());
        };
        assert_eq!(row["oracle"], normal.trim());
        assert_eq!(row["oracle_kind"], "smoke_only");
        assert_eq!(row["oracle_strength"], "smoke");
        assert_eq!(row["miss"], "weak_assertion");
    }
    Ok(())
}

#[test]
fn python_parameterization_and_uncertain_admission_are_not_assertions() -> Result {
    let dir = tempfile::tempdir()?;
    for (body, class, miss) in [
        (
            "import pytest\n@pytest.mark.parametrize('x', [1, 2])\ndef test_param(x):\n    score(x)\n",
            "weakly_exposed",
            Some("no_assertion"),
        ),
        (
            "from src.subject import score as s\ndef test_alias():\n    s(0)\n",
            "weakly_exposed",
            Some("no_assertion"),
        ),
        (
            "def test_helper():\n    check_value(score(1))\n",
            "weakly_exposed",
            None,
        ),
        (
            "import pytest\n@pytest.mark.xfail\ndef test_score():\n    assert score(1) == 8\n",
            "static_unknown",
            None,
        ),
        (
            "import unittest\nclass TestScore(unittest.TestCase):\n    @unittest.expectedFailure\n    def test_score(self):\n        self.assertEqual(score(1),8)\n",
            "static_unknown",
            None,
        ),
    ] {
        let finding = score(dir.path(), body, class)?;
        let [row] = rows(&finding)? else {
            return Err(format!("expected one row for {body}").into());
        };
        assert_eq!(row["oracle"], "", "{body}");
        assert_eq!(row["miss"].as_str(), miss, "{body}");
        assert_eq!(
            row["why"].as_str(),
            miss.map(|_| "has no assertion"),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn python_boundary_fact_stays_with_the_row_that_missed_it() -> Result {
    let dir = tempfile::tempdir()?;
    let source = "def can_reserve(qty, on_hand):\n    if qty >= on_hand:\n        return True\n    return False\n";
    // The weak sibling stays off the boundary: a truthiness call on it
    // (`can_reserve(4, 4)`) may already catch the edit, so the boundary fact
    // is withheld instead (#17344).
    let tests = "from src.subject import can_reserve\ndef test_off_boundary():\n    assert can_reserve(5, 3) == True\n\ndef test_weak_off_boundary():\n    assert can_reserve(4, 3)\n";
    let run_case = |tests: &str, class| {
        check(
            dir.path(),
            source,
            "    if qty > on_hand:",
            "    if qty >= on_hand:",
            tests,
            class,
        )
    };
    let finding = run_case(tests, "weakly_exposed")?;
    let [off, on] = rows(&finding)? else {
        return Err("expected two boundary rows".into());
    };
    assert_eq!(off["name"], "test_off_boundary");
    assert_eq!(off["miss"], "missing_input");
    assert_eq!(off["why"], "no test input reaches `qty == on_hand`");
    assert_eq!(on["name"], "test_weak_off_boundary");
    assert_eq!(on["miss"], "weak_assertion");
    assert_eq!(
        on["why"],
        "assertion too weak to tell the old behavior from the new"
    );
    check_projections(dir.path(), &finding)?;
    let exposed = run_case(&tests.replace("5, 3", "4, 4"), "exposed")?;
    assert!(rows(&exposed)?.iter().all(|r| r["miss"].is_null()));
    Ok(())
}

#[test]
fn python_exception_miss_distinguishes_a_partial_message_from_a_broad_type() -> Result {
    let dir = tempfile::tempdir()?;
    let source = "def check(x):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    return x\n";
    for (prefix, observer, miss) in [
        (
            "import pytest\ndef test_error():\n",
            "pytest.raises(Exception)",
            "weak_assertion",
        ),
        (
            "import unittest\nclass TestCheck(unittest.TestCase):\n    def test_error(self):\n",
            "self.assertRaises(Exception)",
            "weak_assertion",
        ),
        (
            "import pytest\ndef test_error():\n",
            "pytest.raises(ValueError, match=\"negative value\")",
            "missing_exact_assertion",
        ),
        (
            "import unittest\nclass TestCheck(unittest.TestCase):\n    def test_error(self):\n",
            "self.assertRaisesRegex(ValueError,\"negative value\")",
            "missing_exact_assertion",
        ),
    ] {
        let indent = if prefix.contains("unittest") {
            "        "
        } else {
            "    "
        };
        let tests = format!(
            "from src.subject import check\n{prefix}{indent}with {observer}:\n{indent}    check(-1)\n"
        );
        let finding = check(
            dir.path(),
            source,
            "        raise ValueError(\"negative value: must be at least zero\")",
            "        raise ValueError(\"negative value: must be at most zero\")",
            &tests,
            "weakly_exposed",
        )?;
        let [row] = rows(&finding)? else {
            return Err(format!("expected one row for {observer}").into());
        };
        assert_eq!(row["oracle"], observer);
        assert_eq!(row["miss"], miss);
        if miss == "missing_exact_assertion" {
            assert_eq!(
                row["why"],
                "no assertion pins `message \"negative value: must be at most zero\"`"
            );
            check_projections(dir.path(), &finding)?;
        }
    }
    Ok(())
}

#[test]
fn python_field_and_alias_rows_preserve_observation_uncertainty() -> Result {
    let dir = tempfile::tempdir()?;
    let field = check(
        dir.path(),
        "def record():\n    return {\"status\": \"ready\", \"count\": 3}\n",
        "    return {\"status\": \"waiting\", \"count\": 3}",
        "    return {\"status\": \"ready\", \"count\": 3}",
        "from src.subject import record\ndef test_broad():\n    assert \"status\" in record()\ndef test_other():\n    assert record()[\"count\"] == 3\n",
        "weakly_exposed",
    )?;
    let [other, broad] = rows(&field)? else {
        return Err("expected two field rows".into());
    };
    assert_eq!(other["name"], "test_other");
    assert_eq!(other["oracle"], "assert record()[\"count\"] == 3");
    assert_eq!(broad["name"], "test_broad");
    assert_eq!(broad["miss"], "weak_assertion");
    check_projections(dir.path(), &field)?;

    let uncertain = check(
        dir.path(),
        "class Stats:\n    def __init__(self):\n        self.writes = 0\n        self.hits = 0\n\n    def record_write(self):\n        self.writes += 1\n",
        "        self.writes = self.writes + 1",
        "        self.writes += 1",
        "from src.subject import Stats\n\ndef check_writes(obj, other):\n    assert obj.writes == other.writes\n\ndef test_writes():\n    stats = Stats()\n    stats.record_write()\n    other = stats\n    check_writes(stats, other)\n",
        "weakly_exposed",
    )?;
    let [row] = rows(&uncertain)? else {
        return Err("expected one alias row".into());
    };
    assert_eq!(row["miss"], "observation_unconfirmed");
    assert_eq!(
        row["why"],
        "ripr could not confirm that this assertion observes the changed behavior"
    );
    check_projections(dir.path(), &uncertain)
}

#[test]
fn python_membership_check_on_the_owner_result_withholds_the_repair_card() -> Result {
    // #17435: `assertIn(owner(..), cache)` already compares the changed
    // result with a collection, so a ready card asking for a new exact check
    // would hide that the existing test may already notice the edit.
    let source = "def typedkey(*args):\n    return args + tuple(map(type, args[1:]))\n";
    let tests = |assertion: &str, class_body: &str| {
        format!(
            "import unittest\nfrom src.subject import typedkey\n\nclass KeysTest(unittest.TestCase):\n{class_body}    def test_typed(self):\n        cache = {{typedkey(1): 0}}\n        {assertion}\n"
        )
    };
    let run_case = |tests: &str, class: &str| {
        let dir = tempfile::tempdir()?;
        let finding = check(
            dir.path(),
            source,
            "    return args + tuple(map(type, args))",
            "    return args + tuple(map(type, args[1:]))",
            tests,
            class,
        )?;
        let human = run(dir.path(), "check", &["--format", "human"])?;
        Ok::<_, Box<dyn Error>>((finding, human))
    };
    let withheld = |finding: &Value| {
        finding["evidence"].as_array().is_some_and(|lines| {
            lines.iter().any(|line| {
                line.as_str()
                    .is_some_and(|line| line.starts_with("uncredited_membership_assertion: "))
            })
        })
    };
    for assertion in [
        "self.assertIn(typedkey(1), cache)",
        "self.assertNotIn(typedkey(2), cache)",
        "assert typedkey(1) in cache",
        "assert typedkey(2) not in cache",
    ] {
        let (finding, human) = run_case(&tests(assertion, ""), "weakly_exposed")?;
        assert!(withheld(&finding), "{assertion}: {finding}");
        assert_eq!(finding["recommended_next_step"], "", "{assertion}");
        assert!(
            finding["missing"][0].as_str().is_some_and(|text| text
                .contains("already checks the result of `typedkey` against a collection")),
            "{assertion}: {finding}"
        );
        assert!(
            human.contains("No repair is started for this finding ("),
            "{assertion}: {human}"
        );
        assert!(
            !human.contains("ripr agent repair --gap-id"),
            "{assertion}: {human}"
        );
    }
    // A class that replaces `assertIn` may pass on any value, so its call is
    // never read as a membership check.
    let replaced = tests(
        "self.assertIn(typedkey(1), cache)",
        "    def assertIn(self, member, container):\n        pass\n\n",
    );
    let (finding, _) = run_case(&replaced, "static_unknown")?;
    assert!(!withheld(&finding), "{finding}");
    // Controls keep the card: a truthiness check is no membership check, and
    // the owner on the collection side is not a check of the owner's result.
    for assertion in [
        "self.assertTrue(typedkey(1))",
        "self.assertIn(1, typedkey(1))",
    ] {
        let (finding, human) = run_case(&tests(assertion, ""), "weakly_exposed")?;
        assert!(!withheld(&finding), "{assertion}: {finding}");
        assert_ne!(finding["recommended_next_step"], "", "{assertion}");
        assert!(
            human.contains("ripr agent repair --gap-id"),
            "{assertion}: {human}"
        );
    }
    Ok(())
}
