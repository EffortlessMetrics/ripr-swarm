//! Compares the night's failures with the checked-in list of known ones.
//!
//! A lane that is green over 57 failures hides the 58th (#19665). The list
//! must be exact: a repeated failure that is not on it is new, and an entry
//! that passed twice, or that no sample ran, has to leave it. A test that
//! failed only once is reported by the verdict and does not decide here.

use std::collections::{BTreeMap, BTreeSet};

use super::{RunOutcome, TestIdentity, TestObservation, Verdict, classify, hashless};

/// The list's name for a test: the program without its hash, which changes
/// with every build, and the name libtest prints.
fn listed_name(test: &TestIdentity) -> String {
    let (_, _, program) = hashless(&test.target);
    format!("{program} :: {}", test.name)
}

/// The listed tests, each with its issue and reason.
pub(super) fn parse(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut known = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let entry = line.split_once(" | ").and_then(|(test, reason)| {
            let (program, name) = test.split_once(" :: ")?;
            let (issue, why) = reason.trim().strip_prefix('#')?.split_once(' ')?;
            let complete = !program.trim().is_empty()
                && !name.trim().is_empty()
                && !issue.is_empty()
                && issue.bytes().all(|byte| byte.is_ascii_digit())
                && !why.trim().is_empty();
            complete.then(|| (format!("{} :: {}", program.trim(), name.trim()), reason))
        });
        let Some((test, reason)) = entry else {
            return Err(format!(
                "known-failures line {} is not `<test program> :: <test name> | #<issue> <reason>`: {line}",
                index + 1
            ));
        };
        if known
            .insert(test.clone(), reason.trim().to_string())
            .is_some()
        {
            return Err(format!("known-failures line {} repeats {test}", index + 1));
        }
    }
    Ok(known)
}

/// How the night differs from the list.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Difference {
    /// Failed in both samples and is not listed.
    new: Vec<String>,
    /// Listed, and passed in both samples.
    repaired: Vec<String>,
    /// Listed, and in neither sample: renamed, removed or filtered out.
    not_run: Vec<String>,
}

pub(super) fn compare(
    known: &BTreeMap<String, String>,
    first: &RunOutcome,
    second: &RunOutcome,
) -> Difference {
    // Two targets can share a listed name (a library and a binary both called
    // `ripr`), so an entry is repaired only when every such test passed.
    let mut seen: BTreeMap<String, Vec<(TestObservation, TestObservation)>> = BTreeMap::new();
    let tests: BTreeSet<&TestIdentity> = [first, second]
        .into_iter()
        .flat_map(|run| run.failed.iter().chain(&run.passed))
        .collect();
    for test in tests {
        seen.entry(listed_name(test))
            .or_default()
            .push((first.observe(test), second.observe(test)));
    }
    let mut difference = Difference::default();
    for (name, pairs) in &seen {
        let repeated = pairs
            .iter()
            .any(|(one, two)| classify(*one, *two) == Some(Verdict::RepeatedFailure));
        if repeated && !known.contains_key(name) {
            difference.new.push(name.clone());
        }
    }
    for name in known.keys() {
        match seen.get(name) {
            None => difference.not_run.push(name.clone()),
            Some(pairs) => {
                let passed = (TestObservation::ObservedPass, TestObservation::ObservedPass);
                if pairs.iter().all(|pair| *pair == passed) {
                    difference.repaired.push(name.clone());
                }
            }
        }
    }
    difference
}

impl Difference {
    /// What to do about each kind of difference; empty when the night matches.
    fn findings(&self) -> Vec<(String, &[String])> {
        [
            (
                "new: failed in both runs and not listed; repair it, or list it with its issue",
                &self.new,
            ),
            (
                "repaired: listed, but passed in both runs; remove it from the list",
                &self.repaired,
            ),
            (
                "not run: listed, but neither run started it; correct or remove the entry",
                &self.not_run,
            ),
        ]
        .into_iter()
        .filter(|(_, tests)| !tests.is_empty())
        .map(|(meaning, tests)| (format!("{} {meaning}", tests.len()), tests.as_slice()))
        .collect()
    }

    pub(super) fn render(&self, path: &str, known: usize) -> String {
        let mut out = format!("\n### Known failures\n\n{known} listed in `{path}`.\n");
        let findings = self.findings();
        if findings.is_empty() {
            out.push_str("The night matches the list.\n");
        }
        for (meaning, tests) in findings {
            out.push_str(&format!("\n**{meaning}**\n\n"));
            for test in tests {
                out.push_str(&format!("- `{test}`\n"));
            }
        }
        out
    }

    pub(super) fn verdict(&self, path: &str) -> Result<(), String> {
        let findings = self.findings();
        if findings.is_empty() {
            return Ok(());
        }
        Err(format!(
            "the Windows failures differ from {path}: {}",
            findings
                .into_iter()
                .map(|(meaning, _)| meaning)
                .collect::<Vec<_>>()
                .join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::super::judge;
    use super::{Difference, RunOutcome, compare, parse};

    /// One sample of the `ripr` unit program, under a hash of its own.
    fn sample(hash: &str, rows: &[(&str, &str)]) -> RunOutcome {
        let count = |state: &str| rows.iter().filter(|(_, row)| *row == state).count();
        let (passed, failed) = (count("ok"), count("FAILED"));
        let mut log = format!(
            "Running unittests src/lib.rs (target/debug/deps/ripr-{hash}.exe)\nrunning {} tests\n",
            rows.len()
        );
        for (name, row) in rows {
            log.push_str(&format!("test {name} ... {row}\n"));
        }
        let state = if failed == 0 { "ok" } else { "FAILED" };
        log.push_str(&format!("test result: {state}. {passed} passed; {failed} failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"));
        let run = judge(&log, Some(if failed == 0 { 0 } else { 101 }));
        assert!(run.state.is_usable(), "{run:?}");
        assert_eq!((run.passed.len(), run.failed.len()), (passed, failed));
        run
    }

    fn night(
        list: &str,
        first: &[(&str, &str)],
        second: &[(&str, &str)],
    ) -> Result<Difference, String> {
        let hash = "1111111111111111";
        Ok(compare(
            &parse(list)?,
            &sample(hash, first),
            &sample(hash, second),
        ))
    }

    #[test]
    fn a_night_that_matches_the_list_passes() -> Result<(), String> {
        let rows = [("a::known", "FAILED"), ("a::fine", "ok")];
        let difference = night("# note\n\nripr :: a::known | #1 slow\n", &rows, &rows)?;
        assert_eq!(difference, Difference::default());
        assert_eq!(difference.verdict("list.txt"), Ok(()));
        assert!(
            difference
                .render("list.txt", 1)
                .contains("The night matches the list.")
        );
        Ok(())
    }

    #[test]
    fn a_new_repeated_failure_fails_the_night() -> Result<(), String> {
        let rows = [("a::known", "FAILED"), ("a::new", "FAILED")];
        let difference = night("ripr :: a::known | #1 slow\n", &rows, &rows)?;
        assert_eq!(difference.new, ["ripr :: a::new"]);
        let refusal = difference.verdict("list.txt").err().unwrap_or_default();
        assert!(refusal.contains("1 new: failed in both runs"), "{refusal}");
        assert!(!refusal.contains("repaired"), "{refusal}");
        assert!(
            difference
                .render("list.txt", 1)
                .contains("- `ripr :: a::new`")
        );
        Ok(())
    }

    #[test]
    fn a_repaired_or_vanished_entry_has_to_leave_the_list() -> Result<(), String> {
        let rows = [("a::fixed", "ok")];
        let list = "ripr :: a::fixed | #1 slow\nripr :: a::renamed | #2 slow\n";
        let difference = night(list, &rows, &rows)?;
        assert_eq!(difference.repaired, ["ripr :: a::fixed"]);
        assert_eq!(difference.not_run, ["ripr :: a::renamed"]);
        assert!(difference.verdict("list.txt").is_err());
        Ok(())
    }

    /// One failure of two is not a stable result, so it neither turns the
    /// night red nor lets an entry leave the list.
    #[test]
    fn an_unstable_test_does_not_decide() -> Result<(), String> {
        let (bad, good) = ([("a::flaky", "FAILED")], [("a::flaky", "ok")]);
        assert_eq!(night("", &bad, &good)?, Difference::default());
        let listed = "ripr :: a::flaky | #1 slow\n";
        assert_eq!(night(listed, &good, &bad)?, Difference::default());
        Ok(())
    }

    #[test]
    fn a_malformed_or_repeated_line_is_refused() {
        for line in [
            "ripr :: a::b",
            "ripr :: a::b | slow",
            "ripr :: a::b | #1",
            "ripr :: a::b | #x slow",
            "a::b | #1 slow",
        ] {
            let refusal = parse(line).err().unwrap_or_default();
            assert!(refusal.contains("line 1 is not"), "{line}: {refusal}");
        }
        let twice = "ripr :: a::b | #1 slow\nripr :: a::b | #2 slow\n";
        assert_eq!(
            parse(twice).err().as_deref(),
            Some("known-failures line 2 repeats ripr :: a::b")
        );
    }

    #[test]
    fn the_checked_in_list_parses_and_the_nightly_reads_it() {
        let list = include_str!("../../../policy/windows-known-failures.txt");
        assert_eq!(parse(list).err(), None);
        let workflow = include_str!("../../../.github/workflows/windows-advisory.yml");
        assert!(workflow.lines().any(|line| {
            line.trim()
                .starts_with("cargo xtask windows-advisory-summary")
                && line.contains(" --known-failures policy/windows-known-failures.txt ")
        }));
    }
}
