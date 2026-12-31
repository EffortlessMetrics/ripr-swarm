//! Reads libtest listings and results. A run counts only for the tests whose
//! result line was seen, so an exit status of 0 never stands in for a test.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestResult {
    Passed,
    Failed,
    Ignored,
}

/// Names from `--list --format terse`; benchmarks are not tests.
pub fn parse_list(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(str::to_string)
        .collect()
}

/// Removes the notes libtest appends to a name in result lines only.
fn plain_name(name: &str) -> &str {
    for suffix in [" - should panic", " - compile fail", " - compile"] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            return stripped;
        }
    }
    name
}

/// Result per test name. A name reported twice with different results is
/// kept as failed.
pub fn parse_results(text: &str) -> BTreeMap<String, TestResult> {
    let mut results = BTreeMap::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("test ") else {
            continue;
        };
        let Some((name, outcome)) = rest.rsplit_once(" ... ") else {
            continue;
        };
        let outcome = outcome.trim_end();
        let result = if outcome == "ok" || outcome.starts_with("ok <") {
            TestResult::Passed
        } else if outcome == "FAILED" || outcome.starts_with("FAILED <") {
            TestResult::Failed
        } else if outcome == "ignored" || outcome.starts_with("ignored,") {
            TestResult::Ignored
        } else {
            continue;
        };
        let slot = results
            .entry(plain_name(name).to_string())
            .or_insert(result);
        if result == TestResult::Failed {
            *slot = TestResult::Failed;
        }
    }
    results
}

/// Results of documentation tests under names that survive a moved line:
/// rustdoc puts the line into the name, so the k-th example of one item is
/// called `item #k` here.
pub fn parse_doc_results(text: &str) -> BTreeMap<String, TestResult> {
    let mut examples: BTreeMap<String, Vec<(usize, TestResult)>> = BTreeMap::new();
    for (name, result) in parse_results(text) {
        let parts = name
            .split_once(" (line ")
            .and_then(|(item, rest)| Some((item, rest.split(')').next()?.parse().ok()?)));
        let (item, line) = parts.unwrap_or((name.as_str(), 0));
        examples
            .entry(item.to_string())
            .or_default()
            .push((line, result));
    }
    let mut results = BTreeMap::new();
    for (item, mut found) in examples {
        found.sort_by_key(|(line, _)| *line);
        for (index, (_, result)) in found.into_iter().enumerate() {
            results.insert(format!("{item} #{}", index + 1), result);
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_tests_and_skips_benchmarks_and_summary() {
        let text = "a::b: test\nbench_x: benchmark\n\n1 test, 1 benchmark\n";
        assert_eq!(parse_list(text), vec!["a::b".to_string()]);
    }

    #[test]
    fn reads_each_result_and_drops_name_notes() {
        let text = "running 4 tests\ntest a ... ok\ntest b - should panic ... ok\n\
                    test c ... FAILED\ntest d ... ignored, slow\n";
        let results = parse_results(text);
        assert_eq!(results.get("a"), Some(&TestResult::Passed));
        assert_eq!(results.get("b"), Some(&TestResult::Passed));
        assert_eq!(results.get("c"), Some(&TestResult::Failed));
        assert_eq!(results.get("d"), Some(&TestResult::Ignored));
        assert_eq!(results.len(), 4);
    }

    #[test]
    fn a_summary_line_alone_is_no_result() {
        assert!(parse_results("test result: ok. 9 passed; 0 failed").is_empty());
    }

    #[test]
    fn documentation_tests_keep_their_names_when_lines_move() {
        let at = |a, b| {
            format!(
                "test src/a.rs - f (line {a}) ... ok\n\
                 test src/a.rs - f (line {b}) - compile fail ... FAILED\n"
            )
        };
        // 9 before 10 by number, not by spelling.
        let before = parse_doc_results(&at(9, 10));
        assert_eq!(before.get("src/a.rs - f #1"), Some(&TestResult::Passed));
        assert_eq!(before.get("src/a.rs - f #2"), Some(&TestResult::Failed));
        assert_eq!(before, parse_doc_results(&at(12, 13)));
    }

    #[test]
    fn a_failure_is_not_overwritten_by_a_later_pass() {
        let results = parse_results("test a ... FAILED\ntest a ... ok\n");
        assert_eq!(results.get("a"), Some(&TestResult::Failed));
    }
}
