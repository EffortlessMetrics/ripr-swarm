//! `covered_by` test selectors answered by the hosted test shards
//! (RIPR-SPEC-0280 Rule 12, #20418).
//!
//! A test-valued `covered_by` entry needs its selector to name at least one
//! test. Listing it with Cargo made the hosted gates job build the `ripr` and
//! `xtask` test programs, about 21 minutes per run, although the test shards of
//! the same run build, list and run them. The gates job therefore leaves every
//! selector [`selection`] understands to the shard verifier, which looks it up
//! in the lists of the tests that ran.
//!
//! Both sides decide with the same function on the same checkout, so no
//! selector falls between them. One it does not understand is never left to the
//! shards: the gates job builds and lists it as before.

use std::collections::BTreeSet;

use super::{
    FilePolicyHost, FilePolicyTestCommand, TestCoverageObservation, validate_packet_coverage,
};

/// The nextest program and the test name filter of
/// `cargo test -p <package> (--lib | --bin N | --test N | --example N) [filter]`.
#[derive(Debug, PartialEq, Eq)]
struct Selection {
    program: String,
    filter: String,
}

fn selection(command: &str) -> Option<Selection> {
    let mut words = command.split_whitespace();
    if words.next() != Some("cargo") || words.next() != Some("test") {
        return None;
    }
    let (mut package, mut target, mut filter) = (None, None, None);
    while let Some(word) = words.next() {
        let mut value = || {
            words
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with('-'))
        };
        match word {
            "-p" | "--package" if package.is_none() => package = Some(value()?),
            "--lib" if target.is_none() => target = Some(String::new()),
            "--bin" if target.is_none() => target = Some(format!("::bin/{}", value()?)),
            "--test" if target.is_none() => target = Some(format!("::{}", value()?)),
            "--example" if target.is_none() => target = Some(format!("::example/{}", value()?)),
            "--locked" | "--offline" => {}
            name if !name.starts_with('-') && filter.is_none() => filter = Some(name),
            _ => return None,
        }
    }
    Some(Selection {
        program: format!("{}{}", package?, target?),
        filter: filter.unwrap_or_default().to_string(),
    })
}

fn applies(selector: &FilePolicyTestCommand, host: FilePolicyHost) -> bool {
    selector
        .host
        .is_none_or(|declared| declared.applies_to(host))
}

fn observation(
    selector: &FilePolicyTestCommand,
    host: FilePolicyHost,
    selected: Option<Vec<String>>,
) -> TestCoverageObservation {
    TestCoverageObservation {
        selector: selector.clone(),
        host,
        left_to_test_shards: selected.is_none(),
        selected,
        listing: None,
        resolved_in_source: false,
        package_unreached: false,
    }
}

/// Splits the selectors into those the gates job lists itself and rows for the
/// ones it leaves to the shards. A selector for another host stays with the
/// usual path, which reports it as inapplicable without building.
pub(super) fn partition_left_to_test_shards(
    commands: Vec<FilePolicyTestCommand>,
    host: FilePolicyHost,
) -> (Vec<FilePolicyTestCommand>, Vec<TestCoverageObservation>) {
    let (left, to_list): (Vec<_>, Vec<_>) = commands
        .into_iter()
        .partition(|selector| applies(selector, host) && selection(&selector.command).is_some());
    let left = left
        .iter()
        .map(|selector| observation(selector, host, None))
        .collect();
    (to_list, left)
}

/// Checks every selector the gates job left to the shards against `tests`, the
/// `<program> <test>` lines of the tests the shards ran. Returns how many
/// selectors were checked, or every one that selects no test.
pub(crate) fn check_selectors_in_test_lists(
    path: &str,
    tests: &BTreeSet<String>,
) -> Result<usize, Vec<String>> {
    let commands = crate::read_file_policy_test_commands(path).map_err(|error| vec![error])?;
    let host = FilePolicyHost::current().map_err(|error| vec![error])?;
    check_in_lists(path, &commands, host, tests)
}

fn check_in_lists(
    path: &str,
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
    tests: &BTreeSet<String>,
) -> Result<usize, Vec<String>> {
    let mut problems = Vec::new();
    let mut rows = Vec::new();
    for selector in commands.iter().filter(|selector| applies(selector, host)) {
        let Some(Selection { program, filter }) = selection(&selector.command) else {
            continue;
        };
        let selected: Vec<String> = tests
            .iter()
            .filter_map(|line| line.split_once(' '))
            .filter(|(listed, name)| *listed == program && name.contains(&filter))
            .map(|(_, name)| name.to_string())
            .collect();
        if selected.is_empty() {
            problems.push(format!(
                "{path}:{} test-valued `covered_by` selects no test that the shards ran: {}",
                selector.line, selector.command
            ));
        }
        rows.push(observation(selector, host, Some(selected)));
    }
    if rows.is_empty() {
        problems.push(format!("{path} leaves no selector to the test shards"));
    } else if let Err(error) = validate_packet_coverage(&rows) {
        problems.push(error);
    }
    if problems.is_empty() {
        Ok(rows.len())
    } else {
        Err(problems)
    }
}

#[cfg(test)]
#[path = "file_policy_test_lists_tests.rs"]
mod tests;
