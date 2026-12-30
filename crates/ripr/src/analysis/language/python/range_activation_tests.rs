#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Whole-diff custody for combined range-header and body edits (#12948).
use super::*;
use crate::analysis::diff::parse_unified_diff;

fn analyze(source: &str, test: &str, patch: &str) -> Result<Vec<Finding>, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-range-compound-{}-{stamp}",
        std::process::id()
    ));
    for (path, contents) in [
        ("src/subject.py", source),
        ("tests/test_subject.py", test),
        (
            "pyproject.toml",
            "[tool.pytest.ini_options]\npythonpath = ['src']\n",
        ),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("fixture parent")?)
            .map_err(|e| e.to_string())?;
        std::fs::write(path, contents).map_err(|e| e.to_string())?;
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
    let changed = parse_unified_diff(&format!(
        "--- a/src/subject.py\n+++ b/src/subject.py\n{patch}"
    ));
    assert_eq!(changed.len(), 1);
    let result = PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed);
    let _ = std::fs::remove_dir_all(&root);
    Ok(result?.findings)
}

#[test]
fn changed_range_combined_body_edits_withhold_every_finding() -> Result<(), String> {
    let source = "def sum_to(n):\n    acc = 0\n    for i in range(1, n):\n        acc += i\n    return acc\n";
    for (expected, patch) in [
        (
            6,
            "@@ -1,5 +1,5 @@\n def sum_to(n):\n     acc = 0\n-    for i in range(1, n + 1):\n-        acc += 0\n+    for i in range(1, n):\n+        acc += i\n     return acc\n",
        ),
        (
            3,
            "@@ -1,5 +1,5 @@\n def sum_to(n):\n     acc = 0\n-    for i in range(1, n + 1):\n+    for i in range(1, n):\n         acc += i\n-    return acc - n\n+    return acc\n",
        ),
    ] {
        let test = format!(
            "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to(3) == {expected}\n"
        );
        let findings = analyze(source, &test, patch)?;
        assert_eq!(findings.len(), 2, "{findings:?}");
        for finding in findings {
            assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
            assert_ne!(finding.class, ExposureClass::WeaklyExposed);
            assert_eq!(finding.ripr.infect.state, StageState::Unknown);
        }
    }
    Ok(())
}

#[test]
fn changed_range_compound_context_withholds_removed_only_evidence() -> Result<(), String> {
    let source = "def sum_to(n):\n    acc = 0\n    for i in range(1, n):\n        acc += i\n    return acc\n";
    let patch = "@@ -1,6 +1,5 @@\n def sum_to(n):\n     acc = 0\n-    for i in range(1, n + 1):\n+    for i in range(1, n):\n         acc += i\n-    acc += 0\n     return acc\n";
    let tests = "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to(3) == 6\n";
    let findings = analyze(source, tests, patch)?;
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|f| !f.source_currentness.permits_candidate_action())
    );
    assert!(
        findings
            .iter()
            .all(|f| f.class == ExposureClass::StaticUnknown),
        "{findings:?}"
    );
    Ok(())
}

#[test]
fn changed_range_compound_context_preserves_independent_owner_credit() -> Result<(), String> {
    let source = "def sum_to(n):\n    acc = 0\n    for i in range(1, n):\n        acc += i\n    return acc\n\ndef other():\n    return 8\n";
    let patch = "@@ -1,8 +1,8 @@\n def sum_to(n):\n     acc = 0\n-    for i in range(1, n + 1):\n+    for i in range(1, n):\n         acc += i\n     return acc\n \n def other():\n-    return 7\n+    return 8\n";
    let test = "from src.subject import sum_to, other\n\ndef test_sum():\n    assert sum_to(3) == 6\n\ndef test_other():\n    assert other() == 8\n";
    let findings = analyze(source, test, patch)?;
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|f| f.probe.location.line == 3 && f.class == ExposureClass::StaticUnknown)
    );
    assert!(
        findings
            .iter()
            .any(|f| f.probe.location.line == 8 && f.class == ExposureClass::Exposed)
    );
    Ok(())
}

/// Each row is a source, its test, a patch, and the class of every changed
/// line that is not a loop header. The rows were run with pytest: breaking a
/// line that reads `exposed` fails the row's test (#21212).
#[test]
fn an_added_or_moved_loop_leaves_oracle_credit_on_its_siblings() -> Result<(), String> {
    use ExposureClass::{Exposed, StaticUnknown};
    let rows = [
        (
            "added loop with an exact test",
            "def names(items):\n    for item in items:\n        if not item:\n            raise ValueError('empty name')\n    return sorted(items)\n",
            "import pytest\nfrom src.subject import names\n\ndef test_sorted():\n    assert names(['b', 'a']) == ['a', 'b']\n\ndef test_empty():\n    with pytest.raises(ValueError, match='empty name'):\n        names([''])\n",
            "@@ -1,2 +1,5 @@\n def names(items):\n-    return list(items)\n+    for item in items:\n+        if not item:\n+            raise ValueError('empty name')\n+    return sorted(items)\n",
            vec![(3, Exposed), (4, Exposed), (5, Exposed)],
        ),
        (
            "added counted loop with an exact test",
            "def total(n):\n    acc = 0\n    for item in range(n):\n        acc += item\n    return acc\n",
            "from src.subject import total\n\ndef test_total():\n    assert total(4) == 6\n",
            "@@ -1,2 +1,5 @@\n def total(n):\n-    return n\n+    acc = 0\n+    for item in range(n):\n+        acc += item\n+    return acc\n",
            vec![(2, Exposed), (4, Exposed), (5, Exposed)],
        ),
        (
            "added loop with a weak test claims no gap",
            "def total(items):\n    acc = 0\n    for item in items:\n        acc += item\n    return acc\n",
            "from src.subject import total\n\ndef test_total():\n    assert total([1, 2]) is not None\n",
            "@@ -1,2 +1,5 @@\n def total(items):\n-    return len(items)\n+    acc = 0\n+    for item in items:\n+        acc += item\n+    return acc\n",
            vec![(2, StaticUnknown), (4, StaticUnknown), (5, StaticUnknown)],
        ),
        (
            "added loop that a literal empty list never enters",
            "def total(items):\n    acc = 0\n    for item in items:\n        acc += item\n    return acc\n",
            "from src.subject import total\n\ndef test_total():\n    assert total([]) == 0\n",
            "@@ -1,2 +1,5 @@\n def total(items):\n-    return 0\n+    acc = 0\n+    for item in items:\n+        acc += item\n+    return acc\n",
            vec![(2, Exposed), (4, StaticUnknown), (5, Exposed)],
        ),
        (
            "added loop that a named empty list never enters",
            "def total(items):\n    acc = 0\n    for item in items:\n        acc += item\n    return acc\n",
            "from src.subject import total\n\ndef test_total():\n    rows = []\n    assert total(rows) == 0\n",
            "@@ -1,2 +1,5 @@\n def total(items):\n-    return 0\n+    acc = 0\n+    for item in items:\n+        acc += item\n+    return acc\n",
            vec![(2, Exposed), (4, StaticUnknown), (5, Exposed)],
        ),
        (
            "a named list the test fills enters the loop",
            "def total(items):\n    acc = 0\n    for item in items:\n        acc += item\n    return acc\n",
            "from src.subject import total\n\ndef test_total():\n    rows = []\n    rows.append(3)\n    assert total(rows) == 3\n",
            "@@ -1,2 +1,5 @@\n def total(items):\n-    return 0\n+    acc = 0\n+    for item in items:\n+        acc += item\n+    return acc\n",
            vec![(2, Exposed), (4, Exposed), (5, Exposed)],
        ),
        (
            "a replaced header keeps its siblings undecided",
            "def total(items):\n    acc = 0\n    for item in items:\n        acc += item\n    return acc\n",
            "from src.subject import total\n\ndef test_total():\n    assert total([1, 2]) == 3\n",
            "@@ -1,5 +1,5 @@\n def total(items):\n     acc = 0\n-    for item in items[1:]:\n+    for item in items:\n         acc += item\n-    return acc + items[0]\n+    return acc\n",
            vec![(5, StaticUnknown)],
        ),
    ];
    for (name, source, test, patch, expected) in rows {
        let mut read: Vec<_> = analyze(source, test, patch)?
            .into_iter()
            .filter(|finding| finding.source_currentness.permits_candidate_action())
            .map(|finding| (finding.probe.location.line, finding.class))
            .collect();
        read.sort_by_key(|(line, _)| *line);
        let header = source
            .lines()
            .position(|line| line.trim_start().starts_with("for "))
            .ok_or("header")?
            + 1;
        let mut wanted = expected;
        wanted.push((header, StaticUnknown));
        wanted.sort_by_key(|(line, _)| *line);
        assert_eq!(read, wanted, "{name}");
    }
    Ok(())
}

/// A loop that only moved out of a removed `if` has no finding of its own
/// (#21333), and it does not take the credit of the line edited behind it.
#[test]
fn a_loop_that_only_moved_out_leaves_the_edited_line_its_credit() -> Result<(), String> {
    let source = "def total(items, extra):\n    acc = 0\n    for item in items:\n        acc += item\n    return acc + extra\n";
    let test =
        "from src.subject import total\n\ndef test_total():\n    assert total([1, 2], 4) == 7\n";
    let patch = "@@ -1,6 +1,5 @@\n def total(items, extra):\n     acc = 0\n-    if extra:\n-        for item in items:\n-            acc += item\n-    return acc\n+    for item in items:\n+        acc += item\n+    return acc + extra\n";
    let read: Vec<_> = analyze(source, test, patch)?
        .into_iter()
        .filter(|finding| finding.source_currentness.permits_candidate_action())
        .map(|finding| (finding.probe.location.line, finding.class))
        .collect();
    assert_eq!(read, [(5, ExposureClass::Exposed)]);
    Ok(())
}

/// A function the diff adds has no old result a sibling edit could cancel, so
/// a gap in it is as good as credit (#21869). The header keeps its own limit.
#[test]
fn a_loop_in_an_added_function_limits_only_its_header() -> Result<(), String> {
    use ExposureClass::{Exposed, NoStaticPath, StaticUnknown, WeaklyExposed};
    let total = "def total(items):\n    acc = 0\n    for item in items:\n        acc += item\n    return acc\n";
    let exact =
        "from src.subject import total\n\ndef test_total():\n    assert total([1, 2]) == 3\n";
    let weak = "from src.subject import total\n\ndef test_total():\n    assert total([1, 2]) is not None\n";
    let added = |source: &str| {
        let lines: String = source.lines().map(|line| format!("+{line}\n")).collect();
        format!("@@ -0,0 +1,{} @@\n{lines}", source.lines().count())
    };
    let wrapped = "def total(items):\n    acc = 0\n    for item in (\n        items\n    ):\n        acc += item\n    return acc\n";
    let kept = format!("LIMIT = 3\n{total}");
    let beside = format!("@@ -1,1 +1,6 @@\n LIMIT = 3\n{}", {
        let lines: String = total.lines().map(|line| format!("+{line}\n")).collect();
        lines
    });
    // The old function stands in an `if` block, where no owner is read.
    let was_nested = "@@ -1,6 +1,5 @@\n-if FAST:\n-    def total(items):\n-        acc = 1\n-        for item in items[1:]:\n-            acc += item\n-        return acc\n+def total(items):\n+    acc = 0\n+    for item in items:\n+        acc += item\n+    return acc\n";
    let rows = [
        (
            "exact test, new file",
            total,
            exact,
            added(total),
            vec![(2, Exposed), (4, Exposed), (5, Exposed)],
        ),
        (
            "weak test, new file",
            total,
            weak,
            added(total),
            vec![(2, WeaklyExposed), (4, WeaklyExposed), (5, WeaklyExposed)],
        ),
        (
            "weak test, new function in an old file",
            kept.as_str(),
            weak,
            beside,
            vec![(3, WeaklyExposed), (5, WeaklyExposed), (6, WeaklyExposed)],
        ),
        (
            "no test at all",
            total,
            "def test_other():\n    assert 1 + 1 == 2\n",
            added(total),
            vec![(2, NoStaticPath), (4, NoStaticPath), (5, NoStaticPath)],
        ),
        // The body never runs here, and a wrapped header hides that.
        (
            "a wrapped header, exact test with an empty list",
            wrapped,
            "from src.subject import total\n\ndef test_total():\n    assert total([]) == 0\n",
            added(wrapped),
            (2..=7)
                .filter(|line| *line != 3)
                .map(|line| (line, StaticUnknown))
                .collect(),
        ),
        (
            "an old definition in an `if` block",
            total,
            weak,
            was_nested.to_string(),
            vec![(2, StaticUnknown), (4, StaticUnknown), (5, StaticUnknown)],
        ),
    ];
    for (name, source, test, patch, mut wanted) in rows {
        let findings = analyze(source, test, &patch)?;
        let header = source
            .lines()
            .position(|line| line.trim_start().starts_with("for "))
            .ok_or("header")?
            + 1;
        wanted.push((header, StaticUnknown));
        wanted.sort_by_key(|(line, _)| *line);
        let mut read: Vec<_> = findings
            .iter()
            .filter(|finding| finding.source_currentness.permits_candidate_action())
            .filter(|finding| {
                !source
                    .lines()
                    .nth(finding.probe.location.line - 1)
                    .is_some_and(|line| line.starts_with("def ") || line.starts_with("LIMIT"))
            })
            .map(|finding| (finding.probe.location.line, finding.class.clone()))
            .collect();
        read.sort_by_key(|(line, _)| *line);
        assert_eq!(read, wanted, "{name}");
        let reason = findings
            .iter()
            .find(|finding| finding.probe.location.line == header)
            .map(|finding| finding.missing.join(" "))
            .unwrap_or_default();
        assert_eq!(
            reason.contains("newly added code") || reason.contains("this new function"),
            name != "an old definition in an `if` block",
            "{name}: {reason}"
        );
    }
    Ok(())
}

/// An owner's name drops its outer classes and functions, so a method of a
/// nested class that the old file has is no new function (#21869).
#[test]
fn a_method_of_a_nested_class_is_not_taken_for_new() -> Result<(), String> {
    let old = "def total(self, items):\n    acc = 0\n    for item in items[1:]:\n        acc += item + 1\n    return acc\n";
    let new = "def total(self, items):\n    acc = 0\n    for item in items:\n        acc += item\n    return acc\n";
    let nest = |body: &str, depth: usize| -> String {
        body.lines()
            .map(|line| format!("{}{line}\n", "    ".repeat(depth)))
            .collect()
    };
    for (head, tail, depth, call) in [
        (
            "class Outer:\n    class Inner:\n",
            "Inner = Outer.Inner\n",
            2,
            "Inner().total(list()) == 0",
        ),
        (
            "def make():\n    class Box:\n",
            "    return Box()\n",
            2,
            "make().total([0, 2]) == 2",
        ),
        (
            "class Outer:\n    def build(self):\n        class Box:\n",
            "        return Box()\n",
            3,
            "Outer().build().total([0, 2]) == 2",
        ),
        ("class Inner:\n", "", 1, "Inner().total(list()) == 0"),
    ] {
        let source = format!("{head}{}{tail}", nest(new, depth));
        let before = format!("{head}{}{tail}", nest(old, depth));
        let marked = |text: &str, sign: &str| -> String {
            text.lines().map(|line| format!("{sign}{line}\n")).collect()
        };
        let patch = format!(
            "@@ -1,{} +1,{} @@\n{}{}{}{}",
            before.lines().count(),
            source.lines().count(),
            marked(head, " "),
            marked(&nest(old, depth), "-"),
            marked(&nest(new, depth), "+"),
            marked(tail, " "),
        );
        let test = format!("from src.subject import *\n\ndef test_total():\n    assert {call}\n");
        let findings = analyze(&source, &test, &patch)?;
        let read: Vec<_> = findings
            .iter()
            .filter(|finding| {
                finding
                    .probe
                    .expression
                    .trim_start()
                    .starts_with("acc += item")
            })
            .collect();
        assert!(!read.is_empty(), "{head}");
        for finding in read {
            assert_eq!(finding.class, ExposureClass::StaticUnknown, "{head}");
        }
        assert!(
            findings
                .iter()
                .all(|finding| !finding.missing.join(" ").contains("newly added")),
            "{head}: {findings:?}"
        );
    }
    Ok(())
}

/// A class body in a function or method goes by the bare class name.
#[test]
fn a_class_inside_a_function_is_not_taken_for_new() -> Result<(), String> {
    for (head, pad, call) in [
        ("def make():\n", "", "make()"),
        (
            "class Maker:\n    def make(self):\n",
            "    ",
            "Maker().make()",
        ),
    ] {
        let source = format!(
            "{head}{pad}    class Table:\n{pad}        names = []\n{pad}        for index in [2, 3, 4]:\n{pad}            names.append(index)\n{pad}    return Table.names\n"
        );
        let start = head.lines().count() + 3;
        let patch = format!(
            "@@ -{start},2 +{start},2 @@\n-{pad}        for index in range(1, 4):\n-{pad}            names.append(index + 1)\n+{pad}        for index in [2, 3, 4]:\n+{pad}            names.append(index)\n"
        );
        let test = format!(
            "from src.subject import *\n\ndef test_make():\n    assert {call} == [2, 3, 4]\n"
        );
        let findings = analyze(&source, &test, &patch)?;
        assert!(!findings.is_empty(), "{head}");
        for finding in &findings {
            assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
            assert!(
                !finding.missing.join(" ").contains("newly added"),
                "{finding:?}"
            );
        }
    }
    Ok(())
}

/// A comment or string line at the left margin of a method leaves its loop
/// header the only limited line.
#[test]
fn a_left_margin_line_in_a_method_does_not_spread_the_header_limit() -> Result<(), String> {
    use ExposureClass::{Exposed, StaticUnknown};
    for margin in [
        "# note\n",
        "        note = \"\"\"\nfor the record\n\"\"\"\n",
    ] {
        let method = format!(
            "class Box:\n    def total(self, items):\n        acc = 0\n{margin}        for item in items:\n            acc += item\n        return acc\n"
        );
        let source = format!("LIMIT = 3\n{method}");
        let added: String = method.lines().map(|line| format!("+{line}\n")).collect();
        let patch = format!(
            "@@ -1,1 +1,{} @@\n LIMIT = 3\n{added}",
            source.lines().count()
        );
        let test = "from src.subject import Box\n\ndef test_total():\n    assert Box().total([1, 2]) == 3\n";
        let findings = analyze(&source, test, &patch)?;
        for (text, class) in [
            ("acc = 0", Exposed),
            ("for item in items:", StaticUnknown),
            ("acc += item", Exposed),
            ("return acc", Exposed),
        ] {
            let line = source
                .lines()
                .position(|line| line.trim() == text)
                .ok_or(text)?
                + 1;
            let read = findings
                .iter()
                .find(|finding| finding.probe.location.line == line)
                .map(|finding| finding.class.clone());
            assert_eq!(read, Some(class), "{margin}{text}: {findings:?}");
        }
    }
    Ok(())
}

/// A wrapped comprehension and a text line that begin with `for` are no loop
/// header, so the lines beside them keep their reading (#21869).
#[test]
fn a_line_that_only_begins_with_for_is_no_loop_header() -> Result<(), String> {
    use ExposureClass::{Exposed, WeaklyExposed};
    let comprehension = "def total(items):\n    extra = 1\n    return sum([\n        item\n        for item in items]) + extra\n";
    let comprehension_patch = "@@ -1,5 +1,5 @@\n def total(items):\n-    extra = 2\n+    extra = 1\n     return sum([\n         item\n-        for item in items[1:]]) + extra\n+        for item in items]) + extra\n";
    let text = "def total(items):\n    \"\"\"Add up\n    for all items: the sum.\n    \"\"\"\n    return sum(items)\n";
    let text_patch = "@@ -1,5 +1,5 @@\n def total(items):\n     \"\"\"Add up\n-    for some items: the sum.\n+    for all items: the sum.\n     \"\"\"\n-    return sum(items) + 1\n+    return sum(items)\n";
    for (source, patch, line) in [
        (comprehension, comprehension_patch, 2),
        (text, text_patch, 5),
    ] {
        for (check, class) in [("== 4", Exposed), ("is not None", WeaklyExposed)] {
            let test = format!(
                "from src.subject import total\n\ndef test_total():\n    assert total([1, 2]) {check}\n"
            );
            let findings = analyze(source, &test, patch)?;
            let read = findings
                .iter()
                .find(|finding| finding.probe.location.line == line)
                .map(|finding| finding.class.clone());
            assert_eq!(read, Some(class), "{check}: {source}");
            assert!(
                findings
                    .iter()
                    .all(|finding| !finding.missing.join(" ").contains("loop header")),
                "{findings:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn changed_range_compound_ownership_uses_source_coordinates() -> Result<(), String> {
    use super::owners_tests::extract_owners;
    let file = Path::new("src/subject.py");
    let cases = [
        // A deleted loop owner must not lend its insertion point to other().
        (
            "def other():\n    return 8\n",
            "def gone(n):\n    for i in range(n):\n        pass\n\ndef other():\n    return 7\n",
            "@@ -1,6 +1,2 @@\n-def gone(n):\n-    for i in range(n):\n-        pass\n-\n def other():\n-    return 7\n+    return 8\n",
            Vec::<&str>::new(),
        ),
        // The new-side owner starts after inserted lines, unlike old coordinates.
        (
            "# inserted\n\ndef sum_to(n):\n    acc = 0\n    for i in range(n):\n        acc += i\n    return acc\n",
            "def sum_to(n):\n    acc = 0\n    for i in range(n + 1):\n        acc += 0\n    return acc\n",
            "@@ -1,5 +1,7 @@\n+# inserted\n+\n def sum_to(n):\n     acc = 0\n-    for i in range(n + 1):\n-        acc += 0\n+    for i in range(n):\n+        acc += i\n     return acc\n",
            vec!["sum_to"],
        ),
        // A nested helper owns its header; the outer return is independent.
        (
            "def outer():\n    def inner(n):\n        for i in range(n):\n            pass\n    return 8\n",
            "def outer():\n    def inner(n):\n        for i in range(n + 1):\n            pass\n    return 7\n",
            "@@ -1,5 +1,5 @@\n def outer():\n     def inner(n):\n-        for i in range(n + 1):\n+        for i in range(n):\n             pass\n-    return 7\n+    return 8\n",
            vec!["outer.inner"],
        ),
        // A multiline iterator's interior belongs to the native For header.
        (
            "def sum_to(n):\n    acc = 0\n    for i in range(\n        n\n    ):\n        acc += i\n    return acc\n",
            "def sum_to(n):\n    acc = 0\n    for i in range(\n        n + 1\n    ):\n        acc += 0\n    return acc\n",
            "@@ -1,7 +1,7 @@\n def sum_to(n):\n     acc = 0\n     for i in range(\n-        n + 1\n+        n\n     ):\n-        acc += 0\n+        acc += i\n     return acc\n",
            vec!["sum_to"],
        ),
        // A removed loop stays associated with its surviving old qualified owner.
        (
            "def sum_to(n):\n    return 3\n",
            "def sum_to(n):\n    for i in range(n):\n        pass\n    return 2\n",
            "@@ -1,4 +1,2 @@\n def sum_to(n):\n-    for i in range(n):\n-        pass\n-    return 2\n+    return 3\n",
            vec!["sum_to"],
        ),
    ];
    for (source, old, patch, expected) in cases {
        let changed = parse_unified_diff(&format!(
            "--- a/src/subject.py\n+++ b/src/subject.py\n{patch}"
        ));
        let owners = extract_owners(file, source);
        let old_owners = extract_owners(file, old);
        let affected = super::range_activation::compound_loop_owners(
            &changed[0],
            source,
            &owners,
            Some(old),
            &old_owners,
        );
        let names: Vec<_> = owners
            .iter()
            .filter(|owner| affected.contains_key(&owner.symbol_id()))
            .map(|owner| owner.qualified_name.as_str())
            .collect();
        assert_eq!(names, expected, "{patch}");
    }
    Ok(())
}

/// The module owner spans the whole file, so reading its loop headers once per
/// changed top-level line cost O(changed lines x file) (#16426). Every changed
/// line of one owner shares a single read of its span, and the shared read
/// still places a multiline iterator's interior inside its header.
#[test]
fn changed_top_level_lines_read_the_module_loop_headers_once() -> Result<(), String> {
    use super::owners_tests::extract_owners;
    let file = Path::new("src/subject.py");
    let statements: Vec<String> = (0..64).map(|index| format!("x{index} = {index}")).collect();
    let source = format!(
        "{}\nfor i in range(\n    3\n):\n    pass\n",
        statements.join("\n")
    );
    let line_count = source.lines().count();
    let patch = format!(
        "@@ -0,0 +1,{line_count} @@\n{}\n",
        source
            .lines()
            .map(|line| format!("+{line}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let changed = parse_unified_diff(&format!(
        "--- a/src/subject.py\n+++ b/src/subject.py\n{patch}"
    ));
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].added_lines.len(), line_count);
    let owners = extract_owners(file, &source);
    let module = owners
        .iter()
        .find(|owner| owner.name == "<module>")
        .ok_or("module owner")?;
    assert!(
        module.start_line == 1 && module.end_line >= line_count,
        "{module:?}"
    );
    let reads = || super::range_activation::OWNER_LOOP_HEADER_READS.with(std::cell::Cell::get);
    let before = reads();
    let affected =
        super::range_activation::compound_loop_owners(&changed[0], &source, &owners, None, &[]);
    assert!(affected.contains_key(&module.symbol_id()), "{affected:?}");
    let first = reads() - before;
    assert!(
        (1..=2).contains(&first),
        "{first} span reads for {line_count} changed lines"
    );
    // A second pass over the same source reuses the read entirely.
    let again =
        super::range_activation::compound_loop_owners(&changed[0], &source, &owners, None, &[]);
    assert_eq!(again, affected);
    assert_eq!(reads() - before, first);
    // The iterator's interior line (`    3`) is a header line; the body is not.
    let interior = statements.len() + 2;
    let body = statements.len() + 4;
    for (line, expected) in [(interior, true), (body, false), (1, false)] {
        let text = source.lines().nth(line - 1).ok_or("line")?;
        let limit = super::range_activation::loop_context_limit(
            module,
            &source,
            line,
            text,
            None,
            false,
            super::range_activation::LoopEdit::None,
        );
        assert_eq!(limit.is_some(), expected, "line {line}: {text}");
    }
    assert_eq!(reads() - before, first);
    Ok(())
}
