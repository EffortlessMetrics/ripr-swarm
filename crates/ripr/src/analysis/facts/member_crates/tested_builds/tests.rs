use super::{ProjectBuilds, TestCommand, evaluate};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn makefile(text: &str) -> ProjectBuilds {
    let mut builds = ProjectBuilds::default();
    builds.add_commands(text, text, Some(PathBuf::new()));
    builds.add_cfgs(text);
    builds
}

fn workflow(text: &str) -> Vec<TestCommand> {
    let mut builds = ProjectBuilds::default();
    builds.add_workflow(text);
    builds.commands
}

fn at_root(features: &[&str]) -> TestCommand {
    TestCommand {
        directory: Some(PathBuf::new()),
        features: features.iter().map(ToString::to_string).collect(),
        ..TestCommand::default()
    }
}

#[test]
fn commands_that_run_all_tests_are_read() {
    let all = TestCommand {
        all_features: true,
        ..at_root(&[])
    };
    for (line, expected) in [
        ("\tcargo test", at_root(&[])),
        (
            "\t@RUST_LOG=off cargo +stable test --features a,b --locked",
            at_root(&["a", "b"]),
        ),
        (
            "cargo test -F a -F 'b c' -- --nocapture",
            at_root(&["a", "b", "c"]),
        ),
        ("cargo test --features \\\n  \"a b\"", at_root(&["a", "b"])),
        ("cargo nextest run --all-features", all.clone()),
        ("cargo hack test --each-feature", all.clone()),
        ("cargo build && cargo test --all-features", all.clone()),
        (
            "cargo test -p one --package=two --no-default-features",
            TestCommand {
                packages: vec!["one".to_string(), "two".to_string()],
                no_default_features: true,
                ..at_root(&[])
            },
        ),
        (
            "cargo test --workspace --exclude three",
            TestCommand {
                whole_workspace: true,
                excluded: vec!["three".to_string()],
                ..at_root(&[])
            },
        ),
        (
            "cargo test --manifest-path=tools/Cargo.toml",
            TestCommand {
                directory: Some(PathBuf::from("tools")),
                ..TestCommand::default()
            },
        ),
        (
            "FULL := a,b\ncargo test --features $(FULL)",
            at_root(&["a", "b"]),
        ),
    ] {
        assert_eq!(makefile(line).commands, [expected], "{line}");
    }
}

#[test]
fn commands_that_may_leave_tests_out_are_not() {
    for line in [
        "# cargo test --all-features",
        "echo cargo test --all-features",
        "cargo check --tests --all-features",
        "cargo run --all-features",
        "cargo test --no-run --all-features",
        "cargo test --doc --all-features",
        "cargo test --all-features one_name",
        "cargo test --test api --features a",
        "cargo test --features $(UNKNOWN)",
        "FULL = a\nFULL = b\ncargo test --features $(FULL)",
        "cargo hack check --each-feature",
    ] {
        assert_eq!(makefile(line).commands, [], "{line}");
    }
    // What follows `--` is for the test program.
    assert_eq!(
        makefile("cargo test -- --all-features").commands,
        [at_root(&[])]
    );
    // Another directory: which one is not read.
    let moved = makefile("cd fuzz && cargo test --all-features").commands;
    assert_eq!(moved.first().map(|one| one.directory.clone()), Some(None));
}

#[test]
fn a_workflow_step_names_its_directory() {
    let text = "env:\n  STABLE: a,b\njobs:\n  test:\n    steps:\n      - name: cargo test --all-features\n        run: cargo test --features $STABLE\n        working-directory: core\n      - run: |\n          cargo test --features ${{ env.STABLE }}\n      - run: cargo test\n        working-directory: ${{ matrix.dir }}\n";
    let mut core = at_root(&["a", "b"]);
    core.directory = Some(PathBuf::from("core"));
    let mut unknown = at_root(&[]);
    unknown.directory = None;
    assert_eq!(
        workflow(text),
        [core, at_root(&["a", "b"]), unknown.clone()]
    );
    let default = "defaults:\n  run:\n    working-directory: sub\njobs:\n  test:\n    steps:\n      - run: cargo test\n";
    assert_eq!(workflow(default), [unknown]);
}

#[test]
fn an_alias_and_rustflags_are_read() {
    let mut builds = ProjectBuilds::default();
    builds.add_cargo_config(
        "[alias]\nt-all = \"test --all-features\"\nb = [\"build\", \"--all-features\"]\n[build]\nrustflags = [\"--cfg\", \"loom\", \"--cfg=shaky\"]\n",
    );
    assert_eq!(
        builds.commands,
        [TestCommand {
            all_features: true,
            ..at_root(&[])
        }]
    );
    assert_eq!(
        builds.cfgs,
        BTreeSet::from(["loom".to_string(), "shaky".to_string()])
    );
}

#[test]
fn a_condition_is_open_only_for_the_platform() {
    let features = BTreeSet::from(["on".to_string()]);
    let cfgs = BTreeSet::from(["loom".to_string()]);
    for (predicate, expected) in [
        ("feature=\"on\"", Some(true)),
        ("feature=\"off\"", Some(false)),
        ("not(feature=\"off\")", Some(true)),
        ("not(feature=\"on\")", Some(false)),
        ("loom", Some(true)),
        ("shaky", Some(false)),
        ("unix", None),
        ("not(target_os=\"linux\")", None),
        ("any(unix,feature=\"on\")", Some(true)),
        ("any(unix,feature=\"off\")", None),
        ("all(unix,feature=\"off\")", Some(false)),
        ("all(unix,feature=\"on\")", None),
        ("all(loom,feature=\"on\")", Some(true)),
        ("any(shaky,feature=\"off\")", Some(false)),
        ("version(\"1.90\")", Some(false)),
    ] {
        assert_eq!(
            evaluate(predicate, &features, &cfgs),
            expected,
            "{predicate}"
        );
    }
}
