use super::super::{
    INPUT_HEADER, NATIVE_LIST_CONFIG, Options, Outcome, fixture_input, parse_options, verify,
};
use super::*;
use std::fs;
use std::path::PathBuf;

const WORKFLOW: &str = include_str!("../../../../.github/workflows/rust-test-shards.yml");

const METADATA: &str = r#"{"packages":[
{"name":"a","targets":[{"name":"a","kind":["lib"],"test":true},{"name":"a","kind":["bin"],"test":true},
{"name":"build-script-build","kind":["custom-build"],"test":false}]},
{"name":"b","targets":[{"name":"shown","kind":["example"],"test":true},{"name":"quiet","kind":["example"],"test":false},
{"name":"suite","kind":["test"],"test":true},{"name":"included","kind":["test"],"test":false}]},
{"name":"xtask","targets":[{"name":"gate","kind":["test"],"test":true}]}]}"#;

fn args(shard: u32) -> Vec<String> {
    let args: &[&str] = if shard == 1 {
        &["--lib", "--bins", "--example", "shown", "--test", "gate"]
    } else {
        &["--test", "suite"]
    };
    args.iter().map(|arg| arg.to_string()).collect()
}

fn blobs() -> Vec<String> {
    ["1", "2", "3", "4"].map(|digit| digit.repeat(40)).to_vec()
}

struct Fixture(PathBuf);

impl Fixture {
    /// Two green shards; `a`'s program has no test, like `repo-policy`'s.
    fn new(label: &str) -> Result<Self, String> {
        let fixture = Self(crate::tests::temp_dir(&format!("target-kind-{label}")));
        for (shard, tests, built) in [
            (
                1,
                &["a one", "b::example/shown two", "xtask::gate five"][..],
                &["a", "a::bin/a", "b::example/shown", "xtask::gate"][..],
            ),
            (2, &["b::suite three"][..], &["b::suite"][..]),
        ] {
            let dir = fixture.dir(shard);
            fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
            let cases: String = tests
                .iter()
                .filter_map(|test| test.split_once(' '))
                .map(|(program, test)| format!("<testcase classname='{program}' name='{test}'/>"))
                .collect();
            let count = tests.len();
            let built: Vec<_> = built.iter().map(|id| format!("\"{id}\":{{}}")).collect();
            let call = |phase: &str, rest: &[&str]| {
                let mut argv = [
                    "cargo",
                    "nextest",
                    "--tool-config-file",
                    "ripr-ci:/t/c",
                    phase,
                    "--workspace",
                ]
                .map(str::to_string)
                .to_vec();
                argv.extend(args(shard));
                argv.extend(
                    ["--profile", "ci"]
                        .iter()
                        .chain(rest)
                        .map(|arg| arg.to_string()),
                );
                argv.join("\0") + "\0"
            };
            for (name, text) in [
                ("cargo-metadata.json".to_string(), METADATA.to_string()),
                (
                    format!("binaries-{shard}.json"),
                    format!("{{\"rust-binaries\":{{{}}}}}", built.join(",")),
                ),
                (format!("list-{shard}.txt"), tests.join("\n") + "\n"),
                (format!("shard-{shard}.status"), "0\n".to_string()),
                (
                    "junit.xml".to_string(),
                    format!(
                        "<testsuites tests='{count}'><testsuite tests='{count}'>{cases}</testsuite></testsuites>"
                    ),
                ),
                (
                    "nextest-list-tool-config.toml".to_string(),
                    NATIVE_LIST_CONFIG.to_string(),
                ),
                (
                    "native-argv-binaries.bin".to_string(),
                    call(
                        "list",
                        &[
                            "--color",
                            "never",
                            "--list-type",
                            "binaries-only",
                            "--message-format",
                            "json",
                        ],
                    ),
                ),
                (
                    "native-argv-tests.bin".to_string(),
                    call("list", &["--color", "never", "--message-format", "oneline"]),
                ),
                ("native-argv-run.bin".to_string(), call("run", &[])),
                (
                    "run-context.txt".to_string(),
                    format!(
                        "repository=o/r\ncheckout_sha={}\nrun_id=7\nrun_attempt=1\nprofile=ci\nshard={shard}/2\ncommand=cargo nextest run --workspace --profile ci\ntest_targets={}\ncommand_semantics=normalized-test-selection\nnative_list_supervision=native-list-v1\ncargo-nextest 0.9\nrustc 1.95\ncargo 1.95\n{INPUT_HEADER}\n{}\nnextest_exit=0\n",
                        "a".repeat(40),
                        super::name(shard),
                        blobs().join("\n")
                    ),
                ),
            ] {
                fs::write(dir.join(name), text).map_err(|err| err.to_string())?;
            }
        }
        Ok(fixture)
    }

    fn dir(&self, shard: u32) -> PathBuf {
        self.0.join("in").join(format!("t-nextest-shard-{shard}-1"))
    }

    fn change(&self, shard: u32, name: &str, from: &str, to: &str) -> Result<(), String> {
        let path = self.dir(shard).join(name);
        let text = fs::read_to_string(&path).map_err(|err| err.to_string())?;
        let changed = text.replace(from, to);
        assert_ne!(changed, text, "{name} holds no {from:?}");
        fs::write(path, changed).map_err(|err| err.to_string())
    }

    fn verify(&self) -> Result<Outcome, String> {
        Ok(verify(&self.options(true)?, Ok(blobs())))
    }

    fn options(&self, by_target_kind: bool) -> Result<Options, String> {
        let input = fixture_input(&self.0).display().to_string();
        let out = self.0.join("out").display().to_string();
        let sha = "a".repeat(40);
        let mut args: Vec<String> = [
            ("--dir", input.as_str()),
            ("--artifact", "t"),
            ("--attempt", "1"),
            ("--repository", "o/r"),
            ("--sha", &sha),
            ("--run-id", "7"),
            ("--shards", "2"),
            ("--out", &out),
        ]
        .iter()
        .flat_map(|(flag, value)| [flag.to_string(), value.to_string()])
        .collect();
        args.push("--require-native-list-supervision".to_string());
        if by_target_kind {
            args.push("--by-target-kind".to_string());
        }
        parse_options(&args)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_test_target_belongs_to_exactly_one_shard() -> Result<(), String> {
    let unit = selection(METADATA, 1)?;
    let integration = selection(METADATA, 2)?;
    assert_eq!(unit.arguments, args(1));
    assert_eq!(integration.arguments, args(2));
    assert!(unit.programs.is_disjoint(&integration.programs));
    assert_eq!(
        unit.programs
            .union(&integration.programs)
            .collect::<Vec<_>>(),
        [
            "a",
            "a::bin/a",
            "b::example/shown",
            "b::suite",
            "xtask::gate"
        ]
    );
    let bench = METADATA.replace("[\"example\"],\"test\":true", "[\"bench\"],\"test\":true");
    for shard in [1, 2] {
        let refused = selection(&bench, shard);
        assert!(refused.is_err_and(|why| why.contains("which no shard runs")));
    }
    Ok(())
}

#[test]
fn two_kinds_of_program_are_a_complete_cover() -> Result<(), String> {
    let outcome = Fixture::new("green")?.verify()?;
    assert_eq!(outcome.problems, Vec::<String>::new());
    assert!(outcome.summary.contains("test programs built: 5\n"));
    assert!(
        outcome
            .summary
            .contains("programs without a test: a::bin/a\n")
    );
    assert!(outcome.context.contains("(as 2 target kinds)\n"));
    assert!(!outcome.context.contains("test_targets="));
    Ok(())
}

#[test]
fn a_lost_foreign_or_unexplained_program_refuses() -> Result<(), String> {
    for (label, shard, name, from, to, reason) in [
        (
            "lost",
            1,
            "binaries-1.json",
            "\"a::bin/a\":{},",
            "",
            "missing from this shard, e.g. `a::bin/a`",
        ),
        (
            "foreign",
            2,
            "binaries-2.json",
            "\"b::suite\"",
            "\"b::included\":{},\"b::suite\"",
            "not expected in this shard, e.g. `b::included`",
        ),
        (
            "unbuilt",
            2,
            "list-2.txt",
            "b::suite three",
            "b::suite three\nc::x four",
            "listed but not built by this shard, e.g. `c::x`",
        ),
        (
            "unreadable",
            2,
            "binaries-2.json",
            "{",
            "",
            "invalid binaries-2.json",
        ),
        (
            "metadata",
            2,
            "cargo-metadata.json",
            "quiet",
            "silent",
            "cargo metadata differs",
        ),
        (
            "kind",
            2,
            "run-context.txt",
            "test_targets=integration-except-xtask",
            "test_targets=unit-and-xtask",
            "run-context test_targets is `unit-and-xtask`",
        ),
        (
            "no-kind",
            2,
            "run-context.txt",
            "test_targets=integration-except-xtask\n",
            "",
            "run-context has no test_targets",
        ),
        (
            "command",
            1,
            "run-context.txt",
            "--profile ci\n",
            "--profile ci --partition hash:1/2\n",
            "run-context command is",
        ),
        (
            "run-argv",
            2,
            "native-argv-run.bin",
            "suite",
            "other",
            "native run argv changes",
        ),
        (
            "list-argv",
            1,
            "native-argv-tests.bin",
            "--lib\0",
            "",
            "native tests argv changes",
        ),
        (
            "inventory-argv",
            1,
            "native-argv-binaries.bin",
            "--bins\0",
            "",
            "native binaries argv changes",
        ),
    ] {
        let fixture = Fixture::new(label)?;
        fixture.change(shard, name, from, to)?;
        let outcome = fixture.verify()?;
        assert!(
            outcome.problems.iter().any(|why| why.contains(reason)),
            "{label}: {:?}",
            outcome.problems
        );
    }
    Ok(())
}

#[test]
fn a_test_target_both_shards_forgot_refuses() -> Result<(), String> {
    let fixture = Fixture::new("forgotten")?;
    for shard in [1, 2] {
        fixture.change(
            shard,
            "cargo-metadata.json",
            "\"name\":\"included\",\"kind\":[\"test\"],\"test\":false",
            "\"name\":\"included\",\"kind\":[\"test\"],\"test\":true",
        )?;
    }
    let problems = fixture.verify()?.problems;
    assert!(
        problems
            .iter()
            .any(|why| why.contains("missing from this shard, e.g. `b::included`")),
        "{problems:?}"
    );
    Ok(())
}

#[test]
fn the_covered_by_check_needs_shards_by_target_kind() -> Result<(), String> {
    let fixture = Fixture::new("covered-by")?;
    let mut options = fixture.options(true)?;
    assert!(!options.check_covered_by);
    options.check_covered_by = true;
    // The two-program fixture runs none of the ledger's tests.
    let problems = verify(&options, Ok(blobs())).problems;
    assert!(!problems.is_empty());
    let refused = parse_options(&["--check-covered-by", "--shards", "2"].map(str::to_string));
    assert!(refused.is_err_and(|why| why.contains("requires shards by target kind")));
    Ok(())
}

#[test]
fn hash_and_kind_receipts_do_not_stand_in_for_each_other() -> Result<(), String> {
    let fixture = Fixture::new("modes")?;
    let problems = verify(&fixture.options(false)?, Ok(blobs())).problems;
    for reason in ["names test_targets in a hash partition", "list-all.txt"] {
        assert!(
            problems.iter().any(|why| why.contains(reason)),
            "{problems:?}"
        );
    }
    Ok(())
}

/// The workflow selects with jq and the verifier with this module. Run the
/// literal filter over this workspace's own metadata and compare.
#[cfg(target_os = "linux")]
#[test]
fn the_workflow_filter_selects_what_the_verifier_expects() -> Result<(), String> {
    let filter = WORKFLOW
        .split_once("--argjson shard ${{ matrix.shard }} '\n")
        .and_then(|(_, rest)| rest.split_once("end' target/nextest/ci/cargo-metadata.json"))
        .map(|(filter, _)| format!("{filter}end"))
        .ok_or("the workflow has no target selection filter")?;
    let root = crate::tests::temp_dir("target-kind-filter");
    let command = |program: &str, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        crate::run::run_output_owned(program, &args)
    };
    let metadata = command(
        "cargo",
        &[
            "metadata",
            "--no-deps",
            "--locked",
            "--offline",
            "--format-version",
            "1",
        ],
    )?;
    let path = root.join("metadata.json");
    fs::write(&path, &metadata).map_err(|err| err.to_string())?;
    let path = path.display().to_string();
    let mut programs = 0;
    for shard in [1, 2] {
        let expected = selection(&metadata, shard)?;
        programs += expected.programs.len();
        let number = shard.to_string();
        let run = |scope: &str| {
            command(
                "jq",
                &[
                    "-r",
                    "--arg",
                    "scope",
                    scope,
                    "--argjson",
                    "shard",
                    &number,
                    &filter,
                    &path,
                ],
            )
        };
        let workspace = run("workspace")?;
        assert_eq!(workspace.lines().collect::<Vec<_>>(), expected.arguments);
        let without_xtask = run("without-xtask")?;
        assert_eq!(
            without_xtask.lines().count() < expected.arguments.len(),
            shard == 1
        );
        assert!(
            without_xtask
                .lines()
                .all(|line| workspace.lines().any(|all| all == line))
        );
    }
    assert!(programs > 100, "only {programs} test programs");
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}
