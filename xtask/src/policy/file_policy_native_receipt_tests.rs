use super::super::{
    PACKET_COMMON_COMMAND, PACKET_COMMON_SUBJECTS, PACKET_NATIVE_COMMAND, PACKET_NATIVE_SUBJECTS,
    selector_package,
};
use super::prepared::is_probe;
use super::*;

#[track_caller]
fn refused<T>(result: Result<T, String>) {
    assert!(result.is_err_and(|message| !message.is_empty()));
}

#[test]
fn aggregate_deadline_clamps_each_child_and_refuses_exhaustion() -> Result<(), String> {
    assert_eq!(
        super::remaining_native_budget(Duration::from_secs(10), Duration::from_secs(7))?,
        Duration::from_secs(3)
    );
    super::remaining_native_budget(Duration::from_secs(10), Duration::from_secs(10))
        .err()
        .ok_or("exhausted budget accepted")?;
    let started = std::time::Instant::now()
        .checked_sub(Duration::from_secs(1_171))
        .ok_or("clock underflow")?;
    let expired = NativeDeadline { started };
    refused(expired.timeout(Duration::from_secs(30)));
    Ok(())
}

#[cfg(unix)]
#[test]
fn hung_probe_is_refused() -> Result<(), String> {
    let ready = bounded_probe("sh", &["-c", "printf ready"], Duration::from_secs(2))?;
    assert_eq!(ready, b"ready");
    let result = bounded_probe("sh", &["-c", "sleep 2"], Duration::from_millis(50));
    let error = result
        .err()
        .ok_or("sleeping probe unexpectedly succeeded")?;
    assert!(error.contains("timed out"), "{error}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn oversized_probe_output_is_refused() -> Result<(), String> {
    let within = bounded_probe_with_limit("sh", &["-c", "printf 1234"], Duration::from_secs(2), 4)?;
    assert_eq!(within, b"1234");
    let too_large =
        bounded_probe_with_limit("sh", &["-c", "printf 12345"], Duration::from_secs(2), 4);
    too_large.err().ok_or("oversized probe accepted")?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_prefixes_are_rooted_before_inspection() -> Result<(), String> {
    let root = Path::new("C:").join(std::path::MAIN_SEPARATOR_STR);
    assert!(root.is_absolute());
    let drive = inspection_paths(&root.join("alpha").join("beta"))?;
    assert_eq!(drive.first(), Some(&root));
    let unc = inspection_paths(Path::new(r"\\server\share\folder"))?;
    assert_eq!(
        unc.first(),
        Some(&std::path::PathBuf::from(r"\\server\share\"))
    );
    refused(inspection_paths(Path::new(r"C:relative\file")));
    refused(inspection_paths(Path::new(r"\relative\file")));
    Ok(())
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[cfg(unix)]
#[test]
fn fifo_without_writer_is_refused_before_open() -> TestResult {
    if std::env::var("RIPR_NATIVE_FIFO_GUARD_CHILD").as_deref() == Ok("1") {
        let name = std::env::var("RIPR_NATIVE_FIFO_GUARD_PATH")?;
        let error = read_input(Path::new(&name))
            .err()
            .ok_or("FIFO was accepted")?;
        assert!(error.contains("expected regular file/directory"), "{error}");
        println!("native FIFO refused before open");
        return Ok(());
    }
    let root = fs::canonicalize(crate::tests::temp_dir("ripr-native-fifo"))?;
    let fifo = root.join("receipt");
    let name = fifo.to_str().ok_or("non-UTF-8 FIFO path")?;
    bounded_probe("mkfifo", &[name], Duration::from_secs(2))?;
    use std::os::unix::fs::FileTypeExt;
    assert!(fs::symlink_metadata(&fifo)?.file_type().is_fifo());
    let exe = std::env::current_exe()?;
    let args = [
        "--exact".to_string(),
        "policy::file_policy::native_receipt::tests::fifo_without_writer_is_refused_before_open"
            .to_string(),
        "--nocapture".to_string(),
    ];
    let env = [
        ("RIPR_NATIVE_FIFO_GUARD_CHILD", "1"),
        ("RIPR_NATIVE_FIFO_GUARD_PATH", name),
    ];
    let output = crate::run::capture_bytes_in_dir_with_env_budget(
        &exe,
        &args,
        Path::new("."),
        (&env, &[]),
        crate::run::ByteCaptureBudget {
            timeout: Duration::from_secs(5),
            stdout_bytes: 64 * 1024,
            stderr_bytes: 64 * 1024,
        },
        "native FIFO reader control",
    )?;
    assert!(
        !output.timed_out && output.status.is_some_and(|s| s.success()),
        "FIFO reader did not complete successfully"
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("native FIFO refused before open"));
    let regular = root.join("regular");
    fs::write(&regular, "ok")?;
    assert_eq!(read_input(&regular)?, b"ok");
    let link = root.join("link");
    std::os::unix::fs::symlink(&regular, &link)?;
    let error = read_input(&link).err().ok_or("symlink input accepted")?;
    assert!(error.contains("symlink"), "{error}");
    fs::remove_file(&link)?;
    fs::remove_file(&regular)?;
    fs::remove_file(&fifo)?;
    fs::remove_dir(&root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlink_output_parent_preserves_unrelated_sentinel() -> TestResult {
    let root = fs::canonicalize(crate::tests::temp_dir("native-output-parent"))?;
    let outside = root.join("outside");
    fs::create_dir(&outside)?;
    let sentinel = outside.join(RECEIPT_NAME);
    fs::write(&sentinel, "do not replace")?;
    let link = root.join("output-link");
    std::os::unix::fs::symlink(&outside, &link)?;
    let output = link.join(RECEIPT_NAME);
    let error = prepare_output(&output)
        .err()
        .ok_or("symlink parent accepted")?;
    assert!(error.contains("symlink"), "{error}");
    let error = publish_receipt_with(&output, b"new", Write::write_all)
        .err()
        .ok_or("symlink parent published")?;
    assert!(error.contains("symlink"), "{error}");
    assert_eq!(fs::read_to_string(&sentinel)?, "do not replace");
    let missing_output = root.join("new/deep").join(RECEIPT_NAME);
    prepare_output(&missing_output)?;
    publish_receipt_with(&missing_output, b"new", Write::write_all)?;
    assert_eq!(fs::read(&missing_output)?, b"new");
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn overlapping_publications_keep_distinct_temporary_files() -> TestResult {
    overlap("native-overlapping-publication", false)
}

#[test]
fn overlapping_write_failure_cleans_only_its_owned_temporary() -> TestResult {
    overlap("native-overlapping-failure", true)
}

fn overlap(label: &str, fail: bool) -> TestResult {
    let root = fs::canonicalize(crate::tests::temp_dir(label))?;
    let first = root.join(RECEIPT_NAME);
    let second = root.join("other-receipt.json");
    // Publish while the first temporary is open to detect a PID-only name.
    let result = publish_receipt_with(&first, b"first", |file, bytes| {
        publish_receipt_with(&second, b"second", Write::write_all)
            .map_err(std::io::Error::other)?;
        file.write_all(bytes)?;
        if fail {
            return Err(std::io::Error::other("injected outer write failure"));
        }
        Ok(())
    });
    if fail {
        let error = result.err().ok_or("failed outer write was accepted")?;
        assert!(error.contains("injected outer write failure"), "{error}");
        assert!(!first.exists());
    } else {
        result?;
        assert_eq!(fs::read(&first)?, b"first");
    }
    assert_eq!(fs::read(&second)?, b"second");
    assert_eq!(fs::read_dir(&root)?.count(), if fail { 1 } else { 2 });
    if !fail {
        fs::remove_file(&first)?;
    }
    fs::remove_file(&second)?;
    fs::remove_dir(&root)?;
    Ok(())
}

#[test]
fn encoded_receipt_is_bounded_before_the_writer_runs() -> TestResult {
    let root = fs::canonicalize(crate::tests::temp_dir("ripr-native-size"))?;
    let output = root.join(RECEIPT_NAME);
    let limit = usize::try_from(INPUT_LIMIT)?;
    let mut encoded = vec![b' '; limit + 1];
    encoded[..2].copy_from_slice(b"{}");
    encoded[limit] = b'\n';
    let mut invoked = false;
    let rejected = publish_receipt_with(&output, &encoded, |_, _| {
        invoked = true;
        Ok(())
    });
    assert!(
        !invoked && !output.exists(),
        "oversized bytes reached the writer"
    );
    let error = rejected.err().ok_or("oversized inventory accepted")?;
    assert!(error.contains("exceeds input budget"), "{error}");
    assert_eq!(fs::read_dir(&root)?.count(), 0);
    publish_receipt_with(&output, &encoded[..limit], |file, bytes| {
        assert_eq!(bytes.len(), limit);
        file.write_all(b"boundary admitted")
    })?;
    assert_eq!(read_input(&output)?, b"boundary admitted");
    fs::remove_file(&output)?;
    fs::remove_dir(&root)?;
    Ok(())
}

#[test]
fn partial_write_failure_never_publishes_receipt() -> TestResult {
    let root = fs::canonicalize(crate::tests::temp_dir("ripr-native-atomic"))?;
    let output = root.join(RECEIPT_NAME);
    let result = publish_receipt_with(&output, b"complete", |file, _| {
        file.write_all(b"partial")?;
        Err(std::io::Error::other("injected write failure"))
    });
    let error = result.err().ok_or("partial write accepted")?;
    assert!(error.contains("injected write failure"), "{error}");
    assert!(!output.exists());
    assert_eq!(fs::read_dir(&root)?.count(), 0);
    publish_receipt_with(&output, b"complete", Write::write_all)?;
    assert_eq!(fs::read(&output)?, b"complete");
    fs::remove_file(&output)?;
    fs::remove_dir(&root)?;
    Ok(())
}

fn selector(line: usize, command: &str, host: Option<FilePolicyHost>) -> FilePolicyTestCommand {
    FilePolicyTestCommand {
        line,
        command: command.to_owned(),
        host,
    }
}

fn ledger() -> Vec<FilePolicyTestCommand> {
    use FilePolicyHost::{Linux, Unix, Windows};
    let consumer = "cargo test -p ripr --test npm_consumer";
    vec![
        selector(1, PACKET_COMMON_COMMAND, None),
        selector(2, PACKET_NATIVE_COMMAND, Some(Unix)),
        selector(3, "cargo test -p xtask --example example", Some(Linux)),
        selector(4, "cargo test -p ripr --test skipped", Some(Windows)),
        selector(5, consumer, Some(Unix)),
        selector(6, consumer, Some(Unix)),
        selector(7, "cargo test -p ripr --doc", None),
    ]
}

fn listed(commands: &[FilePolicyTestCommand]) -> Vec<TestCoverageObservation> {
    commands
        .iter()
        .map(|selector| {
            let tests: &[&str] = match selector.command.as_str() {
                PACKET_COMMON_COMMAND => &PACKET_COMMON_SUBJECTS,
                PACKET_NATIVE_COMMAND => &PACKET_NATIVE_SUBJECTS,
                _ => &["case"],
            };
            let active = selector
                .host
                .is_none_or(|h| h.applies_to(FilePolicyHost::Linux));
            TestCoverageObservation {
                selector: selector.clone(),
                host: FilePolicyHost::Linux,
                selected: active.then(|| tests.iter().map(|s| (*s).to_owned()).collect()),
                listing: active.then(|| tests.join(": test\n") + ": test\n"),
                resolved_in_source: false,
                package_unreached: false,
                left_to_test_shards: false,
            }
        })
        .collect()
}

#[test]
fn current_linux_ledger_is_exhaustive_and_disjoint() -> Result<(), String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(LEDGER);
    let commands = crate::read_file_policy_test_commands(path.to_str().ok_or("UTF-8 path")?)?;
    let split = partition(&commands)?;
    assert_eq!(split.gate.len() + split.ripr.len(), commands.len());
    let mut targets = BTreeSet::new();
    for selector in &split.ripr {
        assert_eq!(selector_package(&selector.command), Some("ripr"));
        let argv = super::super::covered_by_listing_args(LEDGER, selector)?;
        let (_, target) = ripr_target(&argv).ok_or("unhandled RIPR target")?;
        let module = selector
            .command
            .split_whitespace()
            .find_map(|word| word.split_once("::"));
        targets.insert((target, module.map(|(name, _)| name)));
    }
    // Several declarations share a suite. A target-only check would silently
    // lose a module when another one in the same suite is still selected.
    for (suite, module) in [
        ("suite_c", "causal_delta_fixture"),
        ("suite_c", "cross_crate_reach"),
        ("suite_j_l", "kani_report_cli"),
        ("suite_m", "mcp_stdio"),
        ("suite_n_p", "npm_consumer"),
        ("suite_n_p", "portable_consumer_packet"),
        ("suite_q_r", "related_window_near_owner"),
        ("suite_s_z", "starter_examples"),
        ("suite_s_z", "uncertain_delivery_helper"),
    ] {
        assert!(
            targets.contains(&(suite.into(), Some(module))),
            "missing {suite} {module}::"
        );
    }
    assert!(targets.iter().any(|(target, _)| target == "ripr"));
    for package in ["repo-policy", "xtask"] {
        assert!(
            split
                .gate
                .iter()
                .any(|s| selector_package(&s.command) == Some(package))
        );
    }
    assert!(
        split
            .gate
            .iter()
            .all(|s| selector_package(&s.command) != Some("ripr")
                || s.host.is_some_and(|h| !h.applies_to(FilePolicyHost::Linux)))
    );
    Ok(())
}

#[test]
fn pending_gate_accepts_only_its_original_ledger_once() -> Result<(), String> {
    let commands = ledger();
    let split = partition(&commands)?;
    let pending = PendingReceipt::new(&split, NativeDeadline::start())?;
    let mut calls = 0;
    let mut capture = |selected: &[FilePolicyTestCommand]| {
        calls += 1;
        Ok(listed(selected))
    };
    for change in [2, 4] {
        let mut altered = commands.clone();
        altered[change].command.push_str(" other");
        refused(pending.enumerate(&altered, &mut capture));
    }
    assert_eq!(
        pending.enumerate(&commands, &mut capture)?.len(),
        split.gate.len()
    );
    refused(pending.enumerate(&commands, &mut capture));
    assert_eq!(pending.rows.get().map(Vec::len), Some(split.gate.len()));
    let expired = NativeDeadline {
        started: std::time::Instant::now()
            .checked_sub(Duration::from_secs(1171))
            .ok_or("clock underflow")?,
    };
    let expired = PendingReceipt::new(&split, expired)?;
    let expired_result = expired.enumerate(&commands, &mut capture);
    refused(expired_result);
    assert_eq!(calls, 1);
    assert!(expired.rows.get().is_none());
    Ok(())
}

#[test]
fn every_declaration_has_one_exact_host_and_native_subject() -> Result<(), String> {
    let mut commands = ledger();
    let split = partition(&commands)?;
    let lines = |items: &[FilePolicyTestCommand]| items.iter().map(|s| s.line).collect::<Vec<_>>();
    assert_eq!(lines(&split.gate), [1, 3, 4, 7]);
    assert_eq!(lines(&split.ripr), [2, 5, 6]);
    for (side, selectors) in [(Side::Gate, &split.gate), (Side::Ripr, &split.ripr)] {
        let observed = listed(selectors);
        let complete = rows(side, selectors, &observed)?;
        assert_eq!(complete.len(), selectors.len());
        let mutations: [fn(&mut TestCoverageObservation); 9] = [
            |row| row.selector.command.push_str(" neighbor"),
            |row| row.host = FilePolicyHost::Macos,
            |row| row.selected = Some(vec![]),
            |row| row.selected = Some(vec!["duplicate".into(), "duplicate".into()]),
            |row| row.selected = Some(vec![String::new()]),
            |row| row.package_unreached = true,
            |row| row.left_to_test_shards = true,
            |row| row.resolved_in_source = true,
            |row| row.listing = row.listing.is_none().then(String::new),
        ];
        for i in 0..selectors.len() {
            let mut partial = listed(selectors);
            partial.remove(i);
            refused(rows(side, selectors, &partial));
            for change in mutations {
                let mut bad = listed(selectors);
                change(&mut bad[i]);
                refused(rows(side, selectors, &bad));
            }
        }
        let mut neighbor = listed(selectors);
        neighbor[0].selected = Some(vec!["similar_case".into()]);
        refused(rows(side, selectors, &neighbor));
    }
    for host in [
        FilePolicyHost::Unix,
        FilePolicyHost::Windows,
        FilePolicyHost::Macos,
    ] {
        for command in [
            "cargo test -p ripr --test portable_consumer_packet",
            "cargo test -p ripr --offline  --locked --test suite_n_p portable_consumer_packet::",
            "cargo test -p xtask --bin xtask portable_consumer",
            PACKET_COMMON_COMMAND,
            PACKET_NATIVE_COMMAND,
        ] {
            commands.push(selector(8, command, Some(host)));
            refused(partition(&commands));
            commands.pop();
        }
    }
    commands.push(commands[2].clone());
    refused(partition(&commands));
    commands.pop();
    commands[1].host = None;
    refused(partition(&commands));
    commands[1].host = Some(FilePolicyHost::Unix);
    commands[2].command = "cargo test -p xtask --test".into();
    refused(partition(&commands));
    Ok(())
}

#[test]
fn authorization_rejects_an_ordinary_pr_or_foreign_group() {
    let sha = "2".repeat(40);
    let mut payload = json!({"merge_group":{"head_sha":sha,"base_ref":"refs/heads/main"}});
    assert!(authorized("merge_group", &payload, &sha));
    assert!(!authorized("merge_group", &payload, &"1".repeat(40)));
    assert!(!authorized("push", &payload, &sha));
    payload = json!({"pull_request":{"labels":[{"name":"merge-ready"}]}});
    assert!(!authorized("pull_request", &payload, &sha));
    payload["pull_request"]["labels"] = json!([{"name":"merge-ready"},{"name":"history-sync"}]);
    assert!(authorized("pull_request", &payload, &sha));
    for reference in ["main", "refs/heads/main", "master", "refs/heads/master"] {
        assert!(
            authorized("workflow_dispatch", &json!({"ref":reference}), &sha),
            "{reference}"
        );
    }
    for reference in ["foreign", "refs/tags/main", "refs/heads/master-test", ""] {
        assert!(
            !authorized("workflow_dispatch", &json!({"ref":reference}), &sha),
            "{reference}"
        );
    }
}

#[test]
fn authorization_preserves_explicit_non_main_qualification_only() -> Result<(), String> {
    let sha = "2".repeat(40);
    let repo = "fixture/swarm";
    let request = json!({
        "action":"labeled", "label":{"name":"merge-ready"}, "repository":{"full_name":repo},
        "pull_request":{
            "labels":[{"name":"merge-ready"}],
            "head":{"repo":{"full_name":repo}},
            "base":{"repo":{"full_name":repo},"ref":"maintenance"}
        }
    });
    assert!(authorized("pull_request", &request, &sha));
    for (field, value) in [
        ("/action", json!("synchronize")),
        ("/label/name", json!("other")),
        ("/pull_request/base/ref", json!("main")),
        ("/pull_request/base/ref", json!("refs/heads/main")),
        ("/pull_request/base/ref", json!(" ")),
        ("/pull_request/base/ref", json!("")),
        ("/pull_request/base/ref", Value::Null),
        ("/pull_request/head/repo/full_name", json!("foreign/fork")),
        ("/pull_request/base/repo/full_name", json!("foreign/fork")),
        ("/pull_request/labels", json!([])),
    ] {
        let mut changed = request.clone();
        *changed.pointer_mut(field).ok_or("fixture field missing")? = value;
        assert!(!authorized("pull_request", &changed, &sha), "{field}");
    }
    Ok(())
}

#[test]
fn compiler_probes_cannot_compile_dirty_units() {
    let accepted = |s: &str| is_probe(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
    assert!(accepted("-vV"));
    assert!(accepted(
        "- --crate-name ___ --print=file-names --crate-type bin --print=sysroot --print=cfg -Wwarnings"
    ));
    for invocation in [
        "-vV lib.rs",
        "lib.rs --emit=link",
        "- --emit=metadata --print=cfg",
        "- --crate-name ___ --print=file-names --emit link",
        "- --crate-name ___ lib.rs --print=cfg",
        "--crate-name ripr src/lib.rs --test",
        "- --crate-name ___ --print=file-names -o file",
    ] {
        assert!(!accepted(invocation), "{invocation}");
    }
}
