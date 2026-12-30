use super::super::{
    PACKET_COMMON_COMMAND, PACKET_COMMON_SUBJECTS, PACKET_NATIVE_COMMAND, PACKET_NATIVE_SUBJECTS,
};
use super::*;

const LEDGER: &str = "ledger.toml";

fn selector(line: usize, command: &str, host: Option<FilePolicyHost>) -> FilePolicyTestCommand {
    FilePolicyTestCommand {
        line,
        command: command.to_string(),
        host,
    }
}

fn commands(extra: &[&str]) -> Vec<FilePolicyTestCommand> {
    let mut commands = vec![
        selector(1, PACKET_COMMON_COMMAND, None),
        selector(2, PACKET_NATIVE_COMMAND, Some(FilePolicyHost::Unix)),
        selector(
            3,
            "cargo test -p xtask --bin xtask windows_only",
            Some(FilePolicyHost::Windows),
        ),
        selector(4, "cargo test --manifest-path evals/Cargo.toml", None),
    ];
    commands.extend(
        extra
            .iter()
            .enumerate()
            .map(|(index, command)| selector(10 + index, command, None)),
    );
    commands
}

fn listed(extra: &[&str]) -> BTreeSet<String> {
    PACKET_COMMON_SUBJECTS
        .iter()
        .map(|name| format!("xtask::bin/xtask {name}"))
        .chain(
            PACKET_NATIVE_SUBJECTS
                .iter()
                .map(|name| format!("ripr::suite_n_p {name}")),
        )
        .chain(extra.iter().map(|line| line.to_string()))
        .collect()
}

#[test]
fn a_selector_names_the_program_and_filter_nextest_lists() {
    for (command, program, filter) in [
        (
            "cargo test -p ripr --lib app::receipt::tests",
            "ripr",
            "app::receipt::tests",
        ),
        (
            "cargo test -p xtask --bin xtask --locked --offline a",
            "xtask::bin/xtask",
            "a",
        ),
        (
            "cargo test --package xtask --test rust_activation",
            "xtask::rust_activation",
            "",
        ),
        (
            "cargo test -p xtask --example proof x::y",
            "xtask::example/proof",
            "x::y",
        ),
    ] {
        assert_eq!(
            selection(command),
            Some(Selection {
                program: program.to_string(),
                filter: filter.to_string()
            }),
            "{command}"
        );
    }
}

#[test]
fn a_selector_it_does_not_understand_stays_with_the_gates_job() {
    for command in [
        "cargo test",
        "cargo test -p ripr",
        "cargo test --lib a",
        "cargo test -p ripr --lib a b",
        "cargo test -p ripr --lib --test b",
        "cargo test -p ripr -p xtask --lib",
        "cargo test -p ripr --test",
        "cargo test -p ripr --test --locked",
        "cargo test -p ripr --lib a -- --exact",
        "cargo test -p ripr --lib a -- --ignored",
        "cargo test -p ripr --all-features --lib a",
        "cargo test --manifest-path evals/Cargo.toml --lib a",
        "cargo test --workspace --lib a",
        "cargo xtask check-file-policy",
    ] {
        assert_eq!(selection(command), None, "{command}");
    }
}

#[test]
fn each_selector_is_listed_by_exactly_one_side() {
    let all = commands(&[
        "cargo test -p ripr --lib a",
        "cargo test -p ripr --all-features a",
    ]);
    let (to_list, left) = partition_left_to_test_shards(all.clone(), FilePolicyHost::Linux);
    assert_eq!(
        to_list
            .iter()
            .map(|selector| selector.line)
            .collect::<Vec<_>>(),
        [3, 4, 11]
    );
    assert_eq!(
        left.iter().map(|row| row.selector.line).collect::<Vec<_>>(),
        [1, 2, 10]
    );
    assert!(left.iter().all(|row| row.left_to_test_shards
        && row.selected.is_none()
        && row.render().contains("left_to_test_shards")));
    let checked = check_in_lists(
        LEDGER,
        &all,
        FilePolicyHost::Linux,
        &listed(&["ripr x::a::y"]),
    );
    assert_eq!(checked, Ok(left.len()));
}

#[test]
fn a_selector_without_a_test_that_ran_is_refused() {
    let command = "cargo test -p ripr --test suite_a gone::";
    for (line, found) in [
        ("ripr::suite_a gone::test", true),
        ("ripr::suite_a other::test", false),
        ("ripr::suite_ab gone::test", false),
        ("xtask::suite_a gone::test", false),
        ("ripr gone::test", false),
    ] {
        let checked = check_in_lists(
            LEDGER,
            &commands(&[command]),
            FilePolicyHost::Linux,
            &listed(&[line]),
        );
        if found {
            assert_eq!(checked, Ok(3), "{line}");
        } else {
            assert_eq!(
                checked,
                Err(vec![format!(
                    "ledger.toml:10 test-valued `covered_by` selects no test that the shards ran: {command}"
                )]),
                "{line}"
            );
        }
    }
}

#[test]
fn the_packet_subjects_stay_mandatory() {
    for subject in PACKET_COMMON_SUBJECTS.iter().chain(&PACKET_NATIVE_SUBJECTS) {
        let tests: BTreeSet<_> = listed(&["xtask::bin/xtask portable_consumer::x"])
            .into_iter()
            .filter(|line| !line.ends_with(subject))
            .collect();
        let checked = check_in_lists(LEDGER, &commands(&[]), FilePolicyHost::Linux, &tests);
        assert!(
            checked.is_err_and(|problems| problems
                .iter()
                .any(|problem| problem.contains("lost exact selected subjects"))),
            "{subject}"
        );
    }
}

#[test]
fn a_ledger_that_leaves_nothing_is_refused() {
    let checked = check_in_lists(LEDGER, &[], FilePolicyHost::Linux, &listed(&[]));
    assert!(checked.is_err_and(|problems| problems[0].contains("leaves no selector")));
}
