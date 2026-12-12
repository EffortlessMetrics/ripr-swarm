//! Start from the shared attempt publication API with a prepared Go packet.
//! This exercises the --test-result reader without creating a synthetic finding.
use super::{init_sample_repo, validate_focused_run_input};
use crate::{
    analysis::{
        go_command::{GoCommandRequest, GoTestFocus, focused_test_command},
        go_package::selection::Workspace,
    },
    app::{
        focused_run,
        repair_attempt::{
            self, BeforeArtifactSource, BeforeRepairAttemptIdentity, BeginRepairAttemptOptions,
        },
    },
    config,
    edit_cage::inline_test_region::digest_bytes,
    testing::fixture_git::fixture_git_ok as git,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

const FILE: &str = "tests/price_test.go";
const PKG: &str = "example.org/sample/tests";
const SEAM: &str = "seam:price";
type TestResult = Result<(), Box<dyn std::error::Error>>;

// Captured from the edited external-package fixture with Go 1.27.5,
// go test -json -count=1 ./tests -run '^TestPrice\z/^edge\z'.
const CHILD_EVENTS: &str = r#"{"Time":"2026-12-11T20:56:42.296087612-05:00","Action":"start","Package":"example.org/sample/tests"}
{"Time":"2026-12-11T20:56:42.301270524-05:00","Action":"run","Package":"example.org/sample/tests","Test":"TestPrice"}
{"Time":"2026-12-11T20:56:42.301444022-05:00","Action":"output","Package":"example.org/sample/tests","Test":"TestPrice","Output":"=== RUN   TestPrice\n","OutputType":"frame"}
{"Time":"2026-12-11T20:56:42.301484325-05:00","Action":"run","Package":"example.org/sample/tests","Test":"TestPrice/edge"}
{"Time":"2026-12-11T20:56:42.301486923-05:00","Action":"output","Package":"example.org/sample/tests","Test":"TestPrice/edge","Output":"=== RUN   TestPrice/edge\n","OutputType":"frame"}
{"Time":"2026-12-11T20:56:42.301491555-05:00","Action":"output","Package":"example.org/sample/tests","Test":"TestPrice/edge","Output":"    price_test.go:4: 2\n"}
{"Time":"2026-12-11T20:56:42.301497174-05:00","Action":"output","Package":"example.org/sample/tests","Test":"TestPrice/edge","Output":"--- PASS: TestPrice/edge (0.00s)\n","OutputType":"frame"}
{"Time":"2026-12-11T20:56:42.301500039-05:00","Action":"pass","Package":"example.org/sample/tests","Test":"TestPrice/edge","Elapsed":0}
{"Time":"2026-12-11T20:56:42.301535986-05:00","Action":"output","Package":"example.org/sample/tests","Test":"TestPrice","Output":"--- PASS: TestPrice (0.00s)\n","OutputType":"frame"}
{"Time":"2026-12-11T20:56:42.301538886-05:00","Action":"pass","Package":"example.org/sample/tests","Test":"TestPrice","Elapsed":0}
{"Time":"2026-12-11T20:56:42.301540842-05:00","Action":"output","Package":"example.org/sample/tests","Output":"PASS\n","OutputType":"frame"}
{"Time":"2026-12-11T20:56:42.301789927-05:00","Action":"output","Package":"example.org/sample/tests","Output":"ok  \texample.org/sample/tests\t0.005s\n"}
{"Time":"2026-12-11T20:56:42.301827838-05:00","Action":"pass","Package":"example.org/sample/tests","Elapsed":0.006}
"#;

fn events(child: bool) -> String {
    if child {
        return CHILD_EVENTS.to_owned();
    }
    [
        ("start", ""),
        ("run", "TestPrice"),
        ("pass", "TestPrice"),
        ("pass", ""),
    ]
    .into_iter()
    .map(|(action, test)| {
        let mut event = json!({"Time":"2026-12-11T20:00:00Z","Action":action,"Package":PKG});
        if !test.is_empty() {
            event["Test"] = json!(test);
        }
        if action == "pass" {
            event["Elapsed"] = json!(0.002);
        }
        event.to_string()
    })
    .collect::<Vec<_>>()
    .join("\n")
}

fn write_source(root: &Path, package: &str, body: &str) -> Result<String, std::io::Error> {
    let source = format!(
        "package {package}\nimport \"testing\"\nfunc TestPrice(t *testing.T) {{\n{body}\n}}\nfunc TestSibling(t *testing.T) {{}}\n"
    );
    fs::write(root.join(FILE), &source)?;
    Ok(source)
}

#[test]
fn exact_edited_child_and_external_package_reach_the_shared_result_reader() -> TestResult {
    exercise("price_test", true, false)
}

#[test]
fn edited_top_level_test_reaches_the_shared_result_reader() -> TestResult {
    exercise("price", false, false)
}

#[test]
fn external_dot_import_can_hide_the_same_runtime_name() -> TestResult {
    exercise("price", false, true)
}

fn exercise(package: &str, child: bool, ambiguous: bool) -> TestResult {
    let os = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86" => "386",
        _ => "amd64",
    };
    let repo = tempfile::tempdir()?;
    let root = repo.path();
    init_sample_repo(root)?;
    fs::create_dir(root.join("tests"))?;
    fs::write(root.join("tests/price.go"), "package price\n")?;
    fs::write(root.join("go.mod"), "module example.org/sample\ngo 1.24\n")?;
    fs::write(root.join(".gitignore"), "/target/\n")?;
    fs::write(
        root.join("ripr.toml"),
        format!("[languages.go]\ncontexts=[{{goos='{os}',goarch='{arch}'}}]\n"),
    )?;
    let body = if child {
        r#"t.Run("edge",func(t *testing.T){t.Log(1)})"#
    } else {
        "t.Log(1)"
    };
    if ambiguous {
        fs::write(
            root.join("tests/other_test.go"),
            "package price_test\nimport . \"testing\"\nfunc TestPrice(t *T){}\n",
        )?;
    }
    let original = write_source(root, package, body)?;
    git(root, &["add", "."])?;
    git(root, &["commit", "--no-gpg-sign", "-m", "test source"])?;
    let head = crate::agent::artifact::current_git_head(root)?;
    let identity = BeforeRepairAttemptIdentity::prepare(root, SEAM)?;
    let config = config::load_for_root(root)?;
    let context = config.languages.go.contexts().first().ok_or("no context")?;
    let select = |text: &str| -> Result<_, String> {
        let test = text.find("func TestPrice").ok_or("missing test")?;
        let focus = match text.find("t.Run").filter(|_| child) {
            Some(call) => GoTestFocus::Subtest { test, call },
            None => GoTestFocus::Test(test),
        };
        focused_test_command(
            root,
            GoCommandRequest {
                file: FILE,
                observed: text.as_bytes(),
                context,
                workspace: Workspace::Off,
                focus,
            },
        )
        .map_err(|e| format!("{e:?}"))
    };
    let issued = select(&original)?;
    let packet = json!({"packets":[{
        "seam_id":SEAM, "allowed_edit_surface":[FILE], "forbidden_files":["tests/price.go"],
        "go_test_focus":{
            "test_start":original.find("func TestPrice"), "call_start":original.find("t.Run"),
            "context":context.identity(), "root_workspace":false, "toolchain":"go1.27.5",
        }
    }]});
    let policy = repair_attempt::edit_cage_policy_from_packet(&packet.to_string(), SEAM)?;
    let workflow = root.join("target/ripr/workflow");
    fs::create_dir_all(&workflow)?;
    let packet_path = workflow.join("packet.json");
    fs::write(&packet_path, packet.to_string())?;
    let baseline = workflow.join("baseline.json");
    repair_attempt::write_edit_cage_baseline(root, &baseline, &policy)?;
    let prepared = repair_attempt::begin_repair_attempt_with_identity(
        BeginRepairAttemptOptions {
            root,
            root_argument: root,
            seam_id: SEAM,
            sources: &[
                BeforeArtifactSource {
                    role: "agent_packet",
                    path: &packet_path,
                },
                BeforeArtifactSource {
                    role: "edit_cage_baseline",
                    path: &baseline,
                },
            ],
            expected_repository_head: Some(&head),
            next_command_suffix: None,
            store: None,
        },
        &identity,
    )?;
    let id = &prepared.manifest.repair_attempt_id;
    fs::write(&packet_path, "{}")?;
    let edited = write_source(root, package, &body.replace("Log(1)", "Log(2)"))?;
    let current = select(&edited)?;
    let stream = events(child);
    let claim = json!({
        "schema_version":"0.2","kind":"focused_test_result","attempt_id":id.as_str(),"head":head,"test_file":FILE,
        "events_jsonl":stream,"exit_code":0,"timed_out":false,"cached":false,"stderr":"",
        "go":{"language":"go","runner":"go_test_json","context":context.identity(),
            "before_command_id":issued.command.command_id,"toolchain":"go1.27.5","module":"example.org/sample",
            "package":PKG,"source_package":package,"command":current.command,"source_sha256":digest_bytes(edited.as_bytes()),
            "events_sha256":digest_bytes(stream.as_bytes()),"stderr_sha256":digest_bytes(b"")}
    });
    let upload = tempfile::NamedTempFile::new()?;
    let admit = |input: &Value| -> Result<_, String> {
        fs::write(upload.path(), input.to_string()).map_err(|e| e.to_string())?;
        validate_focused_run_input(root, None, id, &policy, upload.path())
    };
    if ambiguous {
        assert!(matches!(admit(&claim), Err(message) if message.contains("UnknownSubject")));
        return Ok(());
    }
    let run = admit(&claim)?;
    assert_eq!(run.record.counted(), 1);
    assert_eq!(run.record.reported().edited_test, Some("covered"));
    let retained = &run.identity.record;
    assert_eq!(
        focused_run::read_retained_focused_run(retained, id.as_str()),
        Some(run.record.reported())
    );
    let mut replay = claim.clone();
    let changed = stream.replace("2026-12-11", "2026-12-12");
    replay["events_jsonl"] = json!(changed);
    replay["go"]["events_sha256"] = json!(digest_bytes(changed.as_bytes()));
    assert!(!focused_run::same_focused_claim(
        &admit(&replay)?.identity.record,
        retained
    ));
    for (field, value) in [
        ("cached", json!(true)),
        ("timed_out", json!(true)),
        ("exit_code", json!(1)),
        ("stderr", json!("x".repeat(65_537))),
        ("schema_version", json!("0.1")),
    ] {
        let mut wrong = claim.clone();
        wrong[field] = value;
        assert!(admit(&wrong).is_err(), "{field}");
    }
    for pointer in [
        "/attempt_id",
        "/head",
        "/test_file",
        "/go/context",
        "/go/before_command_id",
        "/go/toolchain",
        "/go/source_package",
        "/go/package",
        "/go/module",
        "/go/command/working_directory",
        "/go/command/args/0",
        "/go/command/env_set/0/value",
        "/go/events_sha256",
        "/go/source_sha256",
    ] {
        let mut wrong = claim.clone();
        *wrong
            .pointer_mut(pointer)
            .ok_or_else(|| format!("missing {pointer}"))? = json!("different");
        assert!(admit(&wrong).is_err(), "{pointer}");
    }
    if child {
        let mut parent = claim.clone();
        parent["events_jsonl"] = json!(events(false));
        parent["go"]["events_sha256"] = json!(digest_bytes(events(false).as_bytes()));
        assert!(admit(&parent).is_err());
    } else {
        for body in [
            r#"t.Log(1); if false { t.Run("edge",func(t *testing.T){t.Fatal()}) }"#,
            r#"t.Log(1); if false { t.Run("edge", TestSibling) }"#,
            r#"t.Log(1); if false { run := t.Run; run("edge", TestSibling) }"#,
        ] {
            let added = write_source(root, package, body)?;
            let mut parent = claim.clone();
            parent["go"]["source_sha256"] = json!(digest_bytes(added.as_bytes()));
            parent["go"]["command"] = json!(select(&added)?.command);
            assert!(admit(&parent).is_err(), "{body}");
        }
    }
    let sibling = original.replace(
        "TestSibling(t *testing.T) {}",
        "TestSibling(t *testing.T) {t.Log(2)}",
    );
    fs::write(root.join(FILE), &sibling)?;
    let mut wrong = claim.clone();
    wrong["go"]["source_sha256"] = json!(digest_bytes(sibling.as_bytes()));
    wrong["go"]["command"] = json!(select(&sibling)?.command);
    assert!(admit(&wrong).is_err());
    fs::write(root.join(FILE), &edited)?;
    fs::write(
        root.join("tests/price.go"),
        "package price\nconst Changed = true\n",
    )?;
    wrong = claim.clone();
    wrong["go"]["command"] = json!(select(&edited)?.command);
    assert!(admit(&wrong).is_err());
    fs::write(root.join("tests/price.go"), "package price\n")?;
    let retained_packet =
        repair_attempt::find_manifest_artifact_by_role(&prepared.manifest, "agent_packet")
            .ok_or("before packet was not retained")?;
    let after = repair_attempt::finish_repair_attempt_with_workflow_backups_from(
        root,
        None,
        id,
        &root.join(&retained_packet.path),
        crate::edit_cage::HeadMovement::RequireBaselineHead,
        &[],
        Some(&run.identity),
    )?;
    assert!(after.current);
    assert_eq!(
        after.verdict.status,
        crate::edit_cage::EditCageVerdictStatus::Compliant
    );
    let pending = after.focused_result.ok_or("missing pending result")?;
    assert_eq!(&pending.record, retained);
    assert!(focused_run::same_focused_claim(
        &admit(&claim)?.identity.record,
        &pending.record
    ));
    assert!(!focused_run::same_focused_claim(
        &admit(&replay)?.identity.record,
        &pending.record
    ));
    let manifest = repair_attempt::load_repair_attempt_manifest_from(root, None, id)?;
    assert!(repair_attempt::retained_run::retained_focused_run(&manifest).is_none());
    Ok(())
}
