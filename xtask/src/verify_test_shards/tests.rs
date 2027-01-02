use super::*;

fn check(xml: &str) -> Result<(u64, String), Vec<String>> {
    check_junit(xml, &BTreeSet::from(["bin one".to_string()]), "control")
}

const CASE: &str = "<testcase classname=\"bin\" name=\"one\"/>";

#[test]
fn context_assignments_are_singletons_even_when_values_agree() -> Result<(), String> {
    let options = Options {
        dir: PathBuf::new(),
        artifact: "control".to_string(),
        attempt: "1".to_string(),
        repository: "o/r".to_string(),
        sha: "a".repeat(40),
        run_id: "7".to_string(),
        shards: 4,
        out: PathBuf::new(),
        all_features: false,
        require_native_list_supervision: false,
        by_target_kind: false,
        check_covered_by: false,
        producer_id: None,
        plan_digest: None,
    };
    let valid = format!(
        "repository=o/r\ncheckout_sha={}\nrun_id=7\nrun_attempt=1\nprofile=ci\nshard=2/4\ncommand=cargo nextest run --workspace --profile ci --partition hash:2/4\nnextest_exit=0\n",
        options.sha
    );
    let problems = |text: &str| {
        let mut problems = Vec::new();
        check_context(text, &options, 2, 1, "control", &mut problems);
        problems
    };
    assert!(problems(&valid).is_empty());
    for key in ["shards", "verified_attempts"] {
        for text in [format!("{valid}{key}=1\n"), format!("{key}=1\n{valid}")] {
            assert!(
                problems(&text)
                    .iter()
                    .any(|why| why.contains(&format!("`{key}` is reserved")))
            );
        }
    }
    // Value text may contain '=', while verbose version metadata uses ':' and
    // can repeat across tools. Neither changes scalar key cardinality.
    assert!(
        problems(&format!(
            "{valid}extension_key=left=right\nrelease: 1.95\nrelease: 1.95\ncargo version detail=one\ncargo version detail=two\n"
        ))
        .is_empty()
    );
    for line in valid.lines().chain(["extension_key=left=right"]) {
        let (key, _) = line
            .split_once('=')
            .ok_or_else(|| format!("assignment fixture has no delimiter: {line}"))?;
        let seed = if key == "extension_key" {
            format!("{valid}{line}\n")
        } else {
            valid.clone()
        };
        for duplicate in [line.to_string(), format!("{key}=wrong"), format!(" {line}")] {
            for text in [
                format!("{duplicate}\n{seed}"),
                format!("{seed}{duplicate}\n"),
            ] {
                let found = problems(&text);
                assert!(
                    found
                        .iter()
                        .any(|why| why.contains(&format!("duplicate key `{key}`"))),
                    "duplicate {key} was not rejected: {text}: {found:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn suite_extraction_uses_validated_xml_boundaries() -> Result<(), String> {
    let suite = format!(
        "<testsuite\n tests='1' name='bin' note='a > b'><properties><property name='a' value='b'/></properties>{CASE}<system-out><![CDATA[<testsuite fake> & </testsuites>]]></system-out></testsuite>"
    );
    let xml = format!(
        "<?xml version='1.0'?><!-- <testsuite bogus> --><testsuites tests='1'><!-- <testsuite bogus> -->{suite}</testsuites><!-- </testsuites> -->"
    );
    let (count, body) = check(&xml).map_err(|problems| problems.join("; "))?;
    assert_eq!(count, 1);
    assert_eq!(
        body,
        format!("{suite}\n"),
        "suite payload must survive exactly"
    );
    let combined = format!("<testsuites tests='1'>{body}</testsuites>");
    assert_eq!(parse_junit(&combined)?.identities, ["bin one"]);
    Ok(())
}

#[test]
fn malformed_or_root_dependent_xml_is_rejected() {
    for xml in [
        format!(
            "<testsuites tests='1'><testsuite tests='1' tests='1'>{CASE}</testsuite></testsuites>"
        ),
        format!(
            "<testsuites tests='1'><testsuite tests='1' note='a & b'>{CASE}</testsuite></testsuites>"
        ),
        format!(
            "<testsuites xmlns='urn:other' tests='1'><testsuite tests='1'>{CASE}</testsuite></testsuites>"
        ),
        format!(
            "<testsuites xmlns:x='urn:other' tests='1'><testsuite tests='1' x:note='a'>{CASE}</testsuite></testsuites>"
        ),
        format!(
            "<testsuites xml:lang='en' tests='1'><testsuite tests='1'>{CASE}</testsuite></testsuites>"
        ),
        format!(
            "<!DOCTYPE testsuites [<!ENTITY fake 'one'>]><testsuites tests='1'><testsuite tests='1'>{CASE}</testsuite></testsuites>"
        ),
        format!("junk<testsuites tests='1'><testsuite tests='1'>{CASE}</testsuite></testsuites>"),
    ] {
        assert!(check(&xml).is_err(), "accepted {xml}");
    }
}

#[test]
fn common_receipt_hashes_must_equal_each_expected_input_in_order() {
    let expected: Vec<String> = ['1', '2', '3', '4']
        .map(|c| c.to_string().repeat(40))
        .to_vec();
    let context = |header: &str, hashes: &[String]| {
        format!(
            "cargo-nextest 0.9\nrustc 1.95\ncargo 1.95\n{header}\n{}\n",
            hashes.join("\n")
        )
    };
    let accepted = context(INPUT_HEADER, &expected);
    let problems = |text: &str| {
        let mut problems = Vec::new();
        check_environment(text, Some(&expected), "all shards", &mut problems);
        problems
    };
    assert!(problems(&accepted).is_empty());
    for index in 0..4 {
        let mut wrong = expected.clone();
        wrong[index] = "f".repeat(40);
        let found = problems(&context(INPUT_HEADER, &wrong));
        assert!(found.iter().any(|why| why.contains(INPUT_PATHS[index])));
    }
    let mut reversed = expected.clone();
    reversed.reverse();
    let mut extra = expected.clone();
    extra.push("f".repeat(40));
    for wrong in [
        context(INPUT_HEADER, &reversed),
        context(INPUT_HEADER, &expected[..3]),
        context(INPUT_HEADER, &extra),
        context("input_blobs (wrong order):", &expected),
        format!("{accepted}{INPUT_HEADER}\n{}\n", expected.join("\n")),
    ] {
        assert!(!problems(&wrong).is_empty(), "accepted {wrong}");
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    crate::run::run_output_owned_in(
        "git",
        &args
            .iter()
            .map(|arg| (*arg).to_string())
            .collect::<Vec<_>>(),
        root,
    )
    .map(|text| text.trim().to_string())
}

#[test]
fn expected_inputs_are_committed_blobs_not_dirty_files_or_consensus() -> Result<(), String> {
    let root = crate::tests::temp_dir("shard-input-commit");
    git(&root, &["init", "--quiet"])?;
    for (index, path) in INPUT_PATHS.iter().enumerate() {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(file, format!("input {index}\n")).map_err(|err| err.to_string())?;
    }
    let commit = |message: &str| -> Result<String, String> {
        git(&root, &["add", "."])?;
        git(
            &root,
            &[
                "-c",
                "user.name=Shard Test",
                "-c",
                "user.email=shard@example.invalid",
                "commit",
                "--quiet",
                "--no-gpg-sign",
                "-m",
                message,
            ],
        )?;
        git(&root, &["rev-parse", "HEAD"])
    };
    let first = commit("first")?;
    let old = expected_input_blobs(&root, &first)?;
    for (path, actual) in INPUT_PATHS.iter().zip(&old) {
        assert_eq!(
            actual,
            &git(&root, &["rev-parse", &format!("{first}:{path}")])?
        );
    }
    fs::write(root.join(INPUT_PATHS[1]), "changed config\n").map_err(|err| err.to_string())?;
    assert_eq!(expected_input_blobs(&root, &first)?, old);
    let second = commit("new config")?;
    let new = expected_input_blobs(&root, &second)?;
    assert_ne!(new[1], old[1]);
    let environment = format!(
        "cargo-nextest 0.9\nrustc 1.95\ncargo 1.95\n{INPUT_HEADER}\n{}\n",
        old.join("\n")
    );
    let mut problems = Vec::new();
    check_environment(&environment, Some(&new), "all shards", &mut problems);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains(INPUT_PATHS[1]));
    problems.clear();
    check_environment(
        &environment.replace(&old[1], &new[1]),
        Some(&new),
        "all shards",
        &mut problems,
    );
    assert!(problems.is_empty());
    git(&root, &["replace", &first, &second])?;
    assert_eq!(
        expected_input_blobs(&root, &first)?,
        old,
        "replacement refs are not immutable inputs"
    );
    let tree = git(&root, &["rev-parse", &format!("{second}^{{tree}}")])?;
    let refuses = |invalid: &str| -> Result<(), String> {
        if let Ok(blobs) = expected_input_blobs(&root, invalid) {
            return Err(format!(
                "resolved invalid checkout `{invalid}` to {blobs:?}"
            ));
        }
        Ok(())
    };
    // Invalid revisions are challenged while HEAD has every required input:
    // falling back to HEAD must not look like a missing-input rejection.
    for invalid in ["abc123".to_string(), "f".repeat(40), tree] {
        refuses(&invalid)?;
    }
    fs::remove_file(root.join(INPUT_PATHS[3])).map_err(|err| err.to_string())?;
    let missing = commit("missing workflow")?;
    refuses(&missing)?;
    fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    Ok(())
}

fn attempt_blobs() -> Vec<String> {
    ['1', '2', '3', '4']
        .map(|c| c.to_string().repeat(40))
        .to_vec()
}

fn attempt_options(root: &Path, attempt: u32) -> Options {
    Options {
        dir: fixture_input(root),
        artifact: "integration".to_string(),
        attempt: attempt.to_string(),
        repository: "o/r".to_string(),
        sha: "a".repeat(40),
        run_id: "7".to_string(),
        shards: 2,
        out: root.join("out"),
        all_features: false,
        require_native_list_supervision: false,
        by_target_kind: false,
        check_covered_by: false,
        producer_id: None,
        plan_digest: None,
    }
}

fn put_attempt(root: &Path, shard: u32, attempt: u32) -> Result<PathBuf, String> {
    let dir = root
        .join("in")
        .join(format!("integration-nextest-shard-{shard}-{attempt}"));
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let put =
        |name: &str, text: String| fs::write(dir.join(name), text).map_err(|err| err.to_string());
    put(&format!("shard-{shard}.status"), "0\n".to_string())?;
    put(&format!("list-{shard}.txt"), format!("b{shard} case\n"))?;
    put(
        "junit.xml",
        format!(
            "<testsuites tests='1'><!-- <testsuite decoy> --><testsuite tests='1'><testcase classname='b{shard}' name='case'/><system-out><![CDATA[<testsuite retained>]]></system-out></testsuite></testsuites>"
        ),
    )?;
    put(
        "run-context.txt",
        format!(
            "repository=o/r\ncheckout_sha={}\nrun_id=7\nrun_attempt={attempt}\nprofile=ci\nshard={shard}/2\ncommand=cargo nextest run --workspace --profile ci --partition hash:{shard}/2\ncargo-nextest 0.9\nrustc 1.95\ncargo 1.95\n{INPUT_HEADER}\n{}\nnextest_exit=0\n",
            "a".repeat(40),
            attempt_blobs().join("\n")
        ),
    )?;
    if shard == 1 {
        put("list-all.txt", "b1 case\nb2 case\n".to_string())?;
    }
    Ok(dir)
}

/// Reused receipts must bind to the verifier's independently resolved inputs,
/// not merely agree with one another. Exercise the retained command entry point
/// and ensure a refusal removes the aggregate accepted by its previous call.
#[test]
fn reused_consensus_cannot_replace_expected_identity_or_leave_green_output() -> Result<(), String> {
    let _cwd_guard = crate::acquire_test_cwd_read_guard();
    let root = crate::tests::temp_dir("reused-consensus-authority");
    let sha = git(Path::new("."), &["rev-parse", "HEAD"])?;
    let blobs = expected_input_blobs(Path::new("."), &sha)?;
    let mut receipts = Vec::new();
    for shard in 1..=2 {
        let dir = put_attempt(&root, shard, 1)?;
        let path = dir.join("run-context.txt");
        let original = fs::read_to_string(&path).map_err(|err| err.to_string())?;
        let mut valid = original.replace(&"a".repeat(40), &sha);
        for (old, new) in attempt_blobs().iter().zip(&blobs) {
            valid = valid.replace(old, new);
        }
        receipts.push((path, valid));
    }
    let mut changes = vec![
        (
            "repository=o/r".to_string(),
            "repository=other/repo".to_string(),
            "run-context repository".to_string(),
        ),
        (
            format!("checkout_sha={sha}"),
            format!("checkout_sha={}", "f".repeat(40)),
            "run-context checkout_sha".to_string(),
        ),
        (
            "run_id=7".to_string(),
            "run_id=8".to_string(),
            "run-context run_id".to_string(),
        ),
    ];
    for (path, blob) in INPUT_PATHS.iter().zip(&blobs) {
        changes.push((blob.clone(), "e".repeat(40), format!("input blob `{path}`")));
    }
    let args = vec![
        "--dir".to_string(),
        fixture_input(&root).display().to_string(),
        "--artifact".to_string(),
        "integration".to_string(),
        "--attempt".to_string(),
        "2".to_string(),
        "--repository".to_string(),
        "o/r".to_string(),
        "--sha".to_string(),
        sha,
        "--run-id".to_string(),
        "7".to_string(),
        "--shards".to_string(),
        "2".to_string(),
        "--out".to_string(),
        root.join("out").display().to_string(),
    ];
    for (old, wrong, diagnostic) in changes {
        for (path, valid) in &receipts {
            fs::write(path, valid).map_err(|err| err.to_string())?;
        }
        run(&args)?;
        let accepted =
            fs::read_to_string(root.join("out/run-context.txt")).map_err(|err| err.to_string())?;
        assert!(accepted.lines().any(|line| line == "run_attempt=2"));
        assert!(accepted.lines().any(|line| line == "verified_attempts=1"));
        assert!(root.join("out/junit.xml").is_file());
        for (path, valid) in &receipts {
            let changed = valid.replace(&old, &wrong);
            assert_ne!(changed, *valid, "fixture did not change {diagnostic}");
            fs::write(path, changed).map_err(|err| err.to_string())?;
        }
        assert!(
            run(&args).is_err(),
            "common wrong evidence passed: {diagnostic}"
        );
        assert!(
            !root.join("out/run-context.txt").exists(),
            "stale context: {diagnostic}"
        );
        assert!(
            !root.join("out/junit.xml").exists(),
            "stale JUnit: {diagnostic}"
        );
    }
    fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    Ok(())
}

#[test]
fn partition_commands_reject_legacy_and_mixed_modes() -> Result<(), String> {
    for mode in ["count", "slice"] {
        for mixed in [false, true] {
            let root = crate::tests::temp_dir(&format!("receipt-partition-{mode}-{mixed}"));
            for shard in 1..=2 {
                put_attempt(&root, shard, 1)?;
            }
            let options = attempt_options(&root, 1);
            let valid = verify(&options, Ok(attempt_blobs()));
            assert!(valid.problems.is_empty(), "{:?}", valid.problems);
            for shard in 1..=2 {
                if mixed && shard == 1 {
                    continue;
                }
                let context = root
                    .join("in")
                    .join(format!("integration-nextest-shard-{shard}-1"))
                    .join("run-context.txt");
                let text = fs::read_to_string(&context).map_err(|err| err.to_string())?;
                let changed = text.replace("--partition hash:", &format!("--partition {mode}:"));
                assert_ne!(changed, text, "fixture did not change shard {shard}'s mode");
                fs::write(context, changed).map_err(|err| err.to_string())?;
            }
            let outcome = verify(&options, Ok(attempt_blobs()));
            assert!(
                outcome
                    .problems
                    .iter()
                    .any(|why| why.contains("run-context command")),
                "{mode}/{mixed}: {:?}",
                outcome.problems
            );
            // The complete green inventory is unchanged; only the command is wrong.
            assert!(
                outcome
                    .problems
                    .iter()
                    .all(|why| why.contains("run-context command")),
                "{mode}/{mixed}: {:?}",
                outcome.problems
            );
            fs::remove_dir_all(root).map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

#[test]
fn attempt_selection_preserves_xml_hashes_and_honest_disclosure() -> Result<(), String> {
    for (label, verifying, selected, disclosure) in [
        ("mixed", 2, [1, 2], Some("1,2")),
        ("all-reused", 2, [1, 1], Some("1")),
        ("fresh", 2, [2, 2], None),
        ("selected-full-list", 3, [2, 3], Some("2,3")),
    ] {
        let root = crate::tests::temp_dir(&format!("receipt-integration-{label}"));
        for shard in 1..=2 {
            let old = put_attempt(&root, shard, 1)?;
            if selected[(shard - 1) as usize] > 1 {
                fs::write(old.join(format!("shard-{shard}.status")), "1\n")
                    .map_err(|err| err.to_string())?;
                if shard == 1 {
                    fs::write(old.join("list-all.txt"), "poisoned old workspace\n")
                        .map_err(|err| err.to_string())?;
                }
            }
            put_attempt(&root, shard, selected[(shard - 1) as usize])?;
        }
        let outcome = verify(&attempt_options(&root, verifying), Ok(attempt_blobs()));
        assert!(
            outcome.problems.is_empty(),
            "{label}: {:?}",
            outcome.problems
        );
        assert!(
            outcome
                .context
                .lines()
                .any(|line| line == format!("run_attempt={verifying}"))
        );
        let got: Vec<&str> = outcome
            .context
            .lines()
            .filter_map(|line| line.strip_prefix("verified_attempts="))
            .collect();
        assert_eq!(got, disclosure.into_iter().collect::<Vec<_>>(), "{label}");
        for (index, attempt) in selected.iter().enumerate() {
            assert!(
                outcome.summary.contains(&format!(
                    "shard {}: listed 1, junit tests 1 (attempt {attempt})",
                    index + 1
                )),
                "{}",
                outcome.summary
            );
        }
        assert_eq!(parse_junit(&outcome.junit)?.identities.len(), 2);
        assert_eq!(
            outcome
                .junit
                .matches("<![CDATA[<testsuite retained>]]>")
                .count(),
            2
        );
        fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[test]
fn rejected_summary_retains_selected_status_and_verifying_attempt() -> Result<(), String> {
    let root = crate::tests::temp_dir("rejected-shard-summary");
    put_attempt(&root, 1, 1)?;
    put_attempt(&root, 2, 1)?;
    let status = put_attempt(&root, 2, 2)?.join("shard-2.status");
    let options = attempt_options(&root, 3);
    let green = verify(&options, Ok(attempt_blobs()));
    assert!(green.problems.is_empty());
    assert!(!green.summary.contains("rejected"));
    for (value, expected) in [
        (Some("100"), "recorded nextest exit 100"),
        (Some("143"), "recorded nextest exit 143"),
        (Some("007"), "invalid nextest status"),
        // Over the status byte budget the receipt is refused unread, so its
        // text can never reach the summary.
        (Some("143\n::error::shutdown"), "nextest status unavailable"),
        (None, "nextest status unavailable"),
    ] {
        match value {
            Some(value) => fs::write(&status, value),
            None => fs::remove_file(&status),
        }
        .map_err(|err| err.to_string())?;
        let refused = verify(&options, Ok(attempt_blobs()));
        assert_eq!(refused.problems.len(), 1);
        assert!(
            refused
                .summary
                .contains("Shard verification rejected at attempt 3. Problems: 1.")
        );
        assert!(
            refused
                .summary
                .contains(&format!("shard 2 (attempt 2): {expected}"))
        );
        assert!(!refused.summary.contains("shutdown"));
    }
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

#[test]
fn invalid_latest_attempt_never_falls_back_to_older_green_evidence() -> Result<(), String> {
    for label in [
        "red",
        "missing-status",
        "wrong-attempt",
        "wrong-checkout",
        "wrong-run",
        "duplicate",
        "wrong-blob",
        "malformed-xml",
        "tool-mismatch",
        "wrong-list",
        "wrong-partition-count",
        "wrong-partition-slice",
    ] {
        let root = crate::tests::temp_dir(&format!("receipt-latest-{label}"));
        put_attempt(&root, 1, 1)?;
        put_attempt(&root, 2, 1)?;
        let latest = put_attempt(&root, 2, 2)?;
        let context = latest.join("run-context.txt");
        let text = fs::read_to_string(&context).map_err(|err| err.to_string())?;
        match label {
            "red" => fs::write(latest.join("shard-2.status"), "1\n"),
            "missing-status" => fs::remove_file(latest.join("shard-2.status")),
            "wrong-attempt" => fs::write(&context, text.replace("run_attempt=2", "run_attempt=1")),
            "wrong-checkout" => fs::write(
                &context,
                text.replace(
                    &format!("checkout_sha={}", "a".repeat(40)),
                    &format!("checkout_sha={}", "b".repeat(40)),
                ),
            ),
            "wrong-run" => fs::write(&context, text.replace("run_id=7", "run_id=8")),
            "duplicate" => fs::write(&context, format!("checkout_sha=wrong\n{text}")),
            "wrong-blob" => fs::write(&context, text.replace(&attempt_blobs()[0], &"f".repeat(40))),
            "malformed-xml" => fs::write(latest.join("junit.xml"), "<testsuites>broken"),
            "tool-mismatch" => fs::write(&context, text.replace("rustc 1.95", "rustc different")),
            "wrong-list" => fs::write(latest.join("list-2.txt"), "forged subject\n"),
            "wrong-partition-count" => fs::write(
                &context,
                text.replace("--partition hash:", "--partition count:"),
            ),
            "wrong-partition-slice" => fs::write(
                &context,
                text.replace("--partition hash:", "--partition slice:"),
            ),
            _ => return Err(format!("unknown fixture variant: {label}")),
        }
        .map_err(|err| err.to_string())?;
        let outcome = verify(&attempt_options(&root, 2), Ok(attempt_blobs()));
        assert!(
            !outcome.problems.is_empty(),
            "{label} fell back to old green evidence"
        );
        assert!(
            outcome.summary.contains("attempt 2"),
            "{label}: {}",
            outcome.summary
        );
        if label.starts_with("wrong-partition-") {
            assert!(
                outcome
                    .problems
                    .iter()
                    .any(|why| why.contains("shard 2: run-context command")),
                "{label}: {:?}",
                outcome.problems
            );
        }
        fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[test]
fn latest_shard_rejects_nextest_retry_outcomes_even_with_zero_counts() -> Result<(), String> {
    let root = crate::tests::temp_dir("latest-shard-nextest-retries");
    put_attempt(&root, 1, 1)?;
    put_attempt(&root, 2, 1)?;
    let latest = put_attempt(&root, 2, 2)?.join("junit.xml");
    let options = attempt_options(&root, 3);
    let read = |outcome: &str| -> Result<Outcome, String> {
        let xml = format!(
            "<testsuites tests='1' failures='0' errors='0'>\
             <testsuite tests='1' failures='0' errors='0'>\
             <testcase classname='b2' name='case'>{outcome}\
             <system-out><![CDATA[<flakyError/><rerunError/>]]></system-out>\
             </testcase></testsuite></testsuites>"
        );
        fs::write(&latest, xml).map_err(|err| err.to_string())?;
        Ok(verify(&options, Ok(attempt_blobs())))
    };
    let green = read("")?;
    assert!(green.problems.is_empty(), "{:?}", green.problems);
    assert!(
        green
            .context
            .lines()
            .any(|line| line == "verified_attempts=1,2")
    );

    for tag in ["flakyError", "rerunError", "flakyFailure", "rerunFailure"] {
        let refused = read(&format!("<{tag}/>"))?;
        assert!(
            refused
                .problems
                .contains(&format!("shard 2: junit.xml contains a <{tag}> element")),
            "{tag}: {:?}",
            refused.problems
        );
    }
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

#[test]
fn aggregate_attempt_disclosure_cannot_come_from_source_shards() -> Result<(), String> {
    for selected in [[1, 1], [1, 2], [2, 2]] {
        let root = crate::tests::temp_dir("receipt-reserved-attempts");
        for (index, attempt) in selected.iter().enumerate() {
            let dir = put_attempt(&root, index as u32 + 1, *attempt)?;
            let path = dir.join("run-context.txt");
            let text = fs::read_to_string(&path).map_err(|err| err.to_string())?;
            fs::write(
                path,
                text.replace(
                    INPUT_HEADER,
                    &format!("verified_attempts=99\n{INPUT_HEADER}"),
                ),
            )
            .map_err(|err| err.to_string())?;
        }
        let outcome = verify(&attempt_options(&root, 2), Ok(attempt_blobs()));
        for shard in 1..=2 {
            assert!(
                outcome.problems.iter().any(|why| why.contains(&format!(
                    "shard {shard}: run-context key `verified_attempts` is reserved"
                ))),
                "{:?}",
                outcome.problems
            );
        }
        fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[test]
fn eligible_attempt_aliases_cannot_hide_canonical_or_historical_evidence() -> Result<(), String> {
    for suffix in ["02", "002", "+2"] {
        for layout in [
            "alias-only",
            "alias-first",
            "canonical-first",
            "older-alias",
        ] {
            let root = crate::tests::temp_dir("receipt-attempt-alias");
            put_attempt(&root, 1, 1)?;
            put_attempt(&root, 2, 1)?;
            let canonical = put_attempt(&root, 2, 2)?;
            let alias = canonical.with_file_name(format!("integration-nextest-shard-2-{suffix}"));
            if layout == "canonical-first" {
                fs::create_dir_all(&alias).map_err(|err| err.to_string())?;
                for entry in fs::read_dir(&canonical).map_err(|err| err.to_string())? {
                    let entry = entry.map_err(|err| err.to_string())?;
                    fs::copy(entry.path(), alias.join(entry.file_name()))
                        .map_err(|err| err.to_string())?;
                }
            } else {
                fs::rename(&canonical, &alias).map_err(|err| err.to_string())?;
                if layout == "alias-first" {
                    put_attempt(&root, 2, 2)?;
                }
            }
            let verifying = if layout == "older-alias" { 3 } else { 2 };
            if layout == "older-alias" {
                put_attempt(&root, 2, 3)?;
            } else if layout != "alias-only" {
                // A green alias must never conceal the failing canonical newest attempt.
                fs::write(canonical.join("shard-2.status"), "1\n")
                    .map_err(|err| err.to_string())?;
            }
            let outcome = verify(&attempt_options(&root, verifying), Ok(attempt_blobs()));
            assert!(
                outcome.problems.iter().any(|why| {
                    why.contains("shard 2: noncanonical artifact attempt suffix")
                        && why.contains(suffix)
                }),
                "{suffix}/{layout} must reject the ambiguous layout: {:?}",
                outcome.problems
            );
            fs::remove_dir_all(root).map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

#[test]
fn future_zero_and_non_attempt_artifacts_are_not_selected() -> Result<(), String> {
    let root = crate::tests::temp_dir("receipt-ignored-attempts");
    put_attempt(&root, 1, 1)?;
    put_attempt(&root, 2, 1)?;
    for suffix in ["3", "03", "+3", "0", "00", "not-an-attempt", "4294967296"] {
        fs::create_dir_all(
            root.join("in")
                .join(format!("integration-nextest-shard-2-{suffix}")),
        )
        .map_err(|err| err.to_string())?;
    }
    let outcome = verify(&attempt_options(&root, 2), Ok(attempt_blobs()));
    assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
    assert!(
        outcome
            .context
            .lines()
            .any(|line| line == "verified_attempts=1")
    );
    fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    Ok(())
}

fn flatten_attempt(root: &Path, shard: u32, attempt: u32) -> Result<PathBuf, String> {
    let source = put_attempt(root, shard, attempt)?;
    let staging = root.join("flat-staging");
    fs::rename(source, &staging).map_err(|err| err.to_string())?;
    fs::remove_dir(root.join("in")).map_err(|err| err.to_string())?;
    let flat = root.join("in/nextest/ci");
    fs::create_dir_all(root.join("in/nextest")).map_err(|err| err.to_string())?;
    fs::rename(staging, &flat).map_err(|err| err.to_string())?;
    Ok(flat)
}

#[test]
fn singleton_download_retains_present_shard_but_refuses_missing_cover() -> Result<(), String> {
    let root = crate::tests::temp_dir("singleton-shard-incomplete");
    flatten_attempt(&root, 1, 2)?;
    let outcome = verify(&attempt_options(&root, 2), Ok(attempt_blobs()));
    assert!(
        outcome
            .summary
            .contains("shard 1: listed 1, junit tests 1 (attempt 2)"),
        "{}",
        outcome.summary
    );
    assert!(
        outcome
            .problems
            .iter()
            .any(|why| why.contains("shard 2: artifact is missing")),
        "{:?}",
        outcome.problems
    );
    assert!(
        !outcome.problems.iter().any(|why| why.contains("shard 1:")),
        "{:?}",
        outcome.problems
    );
    assert!(!outcome.problems.is_empty());
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

#[test]
fn singleton_download_accepts_complete_one_shard_run() -> Result<(), String> {
    let root = crate::tests::temp_dir("singleton-shard-complete");
    let flat = flatten_attempt(&root, 1, 1)?;
    let context =
        fs::read_to_string(flat.join("run-context.txt")).map_err(|err| err.to_string())?;
    fs::write(flat.join("run-context.txt"), context.replace("1/2", "1/1"))
        .map_err(|err| err.to_string())?;
    fs::write(flat.join("list-all.txt"), "b1 case\n").map_err(|err| err.to_string())?;
    let mut options = attempt_options(&root, 1);
    options.shards = 1;
    let outcome = verify(&options, Ok(attempt_blobs()));
    assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
    assert!(outcome.context.contains("shards=1/1 verified\n"));
    assert_eq!(parse_junit(&outcome.junit)?.identities, ["b1 case"]);
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

fn complete_singleton(
    root: &Path,
    attempt: u32,
    all_features: bool,
) -> Result<(PathBuf, Options), String> {
    let flat = flatten_attempt(root, 1, attempt)?;
    let context =
        fs::read_to_string(flat.join("run-context.txt")).map_err(|err| err.to_string())?;
    let mut context = context.replace("1/2", "1/1");
    if all_features {
        fs::write(flat.join("doctest.status"), "0\n").map_err(|err| err.to_string())?;
        context = context.replace(
            "--workspace --profile",
            "--workspace --all-features --profile",
        );
    }
    fs::write(flat.join("run-context.txt"), context).map_err(|err| err.to_string())?;
    fs::write(flat.join("list-all.txt"), "b1 case\n").map_err(|err| err.to_string())?;
    let mut options = attempt_options(root, attempt);
    options.shards = 1;
    options.all_features = all_features;
    Ok((flat, options))
}

// Exercise the same command owner that clears and publishes the two aggregates.
// Keep the trusted output outside the input, including when aliasing its parent.
#[cfg(unix)]
#[test]
fn receipt_paths_refuse_links_without_leaving_accepted_outputs()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::symlink;

    fn replace_with_link(path: &Path, target: &Path) -> std::io::Result<()> {
        fs::rename(path, target)?;
        symlink(target, path)
    }

    let _cwd_guard = crate::acquire_test_cwd_read_guard();
    let sha = git(Path::new("."), &["rev-parse", "HEAD"])?;
    let blobs = INPUT_PATHS
        .iter()
        .map(|path| git(Path::new("."), &["rev-parse", &format!("{sha}:{path}")]))
        .collect::<Result<Vec<_>, _>>()?;

    for layout in ["flat", "nested", "named"] {
        for case in [
            "internal leaf",
            "external leaf",
            "context",
            "extra receipt",
            "dangling",
            "cycle",
            "root",
            "ancestor",
            "directory",
            "selected shard",
            "parent traversal",
            "missing",
            "directory substitution",
            "duplicate",
            "identity",
            "partition",
            "newest",
            "unselected list",
        ] {
            if (layout == "flat" && case == "directory")
                || (layout != "named"
                    && matches!(case, "selected shard" | "newest" | "unselected list"))
            {
                continue;
            }
            let root = crate::tests::temp_dir("receipt-paths").canonicalize()?;
            let source = root.join("source");
            let mut input = source.join("in");
            let out = root.join("out");
            let named = layout == "named";
            let (receipt, mut directories) = if named {
                // Older green evidence must never mask an invalid latest attempt.
                let older = put_attempt(&source, 1, 1)?;
                let second = put_attempt(&source, 2, 1)?;
                let latest = put_attempt(&source, 1, 2)?;
                fs::rename(&latest, root.join("staging"))?;
                fs::create_dir(&latest)?;
                let nested = latest.join("ci");
                fs::rename(root.join("staging"), &nested)?;
                (nested, vec![older, second])
            } else {
                let (flat, _) = complete_singleton(&source, 2, false)?;
                if layout == "flat" {
                    input = flat.clone();
                }
                (flat, Vec::new())
            };
            directories.push(receipt.clone());
            for dir in directories {
                let path = dir.join("run-context.txt");
                let mut text = fs::read_to_string(&path)?.replace(&"a".repeat(40), &sha);
                for (old, new) in attempt_blobs().iter().zip(&blobs) {
                    text = text.replace(old, new);
                }
                fs::write(path, text)?;
            }
            let args = |input: &Path, artifact: &str| {
                [
                    "--dir",
                    &input.display().to_string(),
                    "--artifact",
                    artifact,
                    "--attempt",
                    "2",
                    "--repository",
                    "o/r",
                    "--sha",
                    &sha,
                    "--run-id",
                    "7",
                    "--shards",
                    if named { "2" } else { "1" },
                    "--out",
                    &out.display().to_string(),
                ]
                .map(str::to_owned)
            };
            run(&args(&input, "integration"))?;
            let accepted = fs::read_to_string(out.join("run-context.txt"))?;
            assert!(accepted.contains(&format!("checkout_sha={sha}\n")));
            assert_eq!(accepted.contains("verified_attempts=1,2\n"), named);
            let junit = parse_junit(&fs::read_to_string(out.join("junit.xml"))?)?;
            if named {
                assert_eq!(junit.identities, ["b1 case", "b2 case"]);
            } else {
                assert_eq!(junit.identities, ["b1 case"]);
            }
            let mut artifact = "integration";
            let xml = receipt.join("junit.xml");
            let context = receipt.join("run-context.txt");
            let outside = root.join("outside");
            match case {
                "internal leaf" => replace_with_link(&xml, &receipt.join("other"))?,
                "external leaf" => replace_with_link(&xml, &outside)?,
                "context" => replace_with_link(&context, &outside)?,
                "extra receipt" => {
                    fs::create_dir(receipt.join("extra"))?;
                    symlink(&xml, receipt.join("extra/junit.xml"))?;
                }
                "dangling" => symlink("absent", receipt.join("extra"))?,
                "cycle" => symlink(".", receipt.join("cycle"))?,
                "root" => replace_with_link(&input, &outside)?,
                "ancestor" => replace_with_link(&source, &outside)?,
                "directory" => replace_with_link(&receipt, &outside)?,
                "selected shard" => {
                    replace_with_link(&input.join("integration-nextest-shard-1-2"), &outside)?
                }
                "parent traversal" => {
                    input = input
                        .join("..")
                        .join(input.file_name().ok_or("no input name")?)
                }
                "missing" => fs::remove_file(xml)?,
                "directory substitution" => {
                    fs::remove_file(&xml)?;
                    fs::create_dir(xml)?;
                }
                "duplicate" => {
                    fs::create_dir(receipt.join("extra"))?;
                    fs::copy(&xml, receipt.join("extra/junit.xml"))?;
                }
                "identity" => fs::write(
                    &context,
                    fs::read_to_string(&context)?.replace("run_id=7", "run_id=8"),
                )?,
                "partition" => fs::write(receipt.join("list-all.txt"), "b1 case\nabsent case\n")?,
                "newest" => fs::write(receipt.join("shard-1.status"), "1\n")?,
                "unselected list" => {
                    artifact = "../integration";
                    let child = "integration-nextest-shard-1-2";
                    fs::rename(input.join(child), source.join(child))?;
                }
                _ => return Err(format!("unknown case {case}").into()),
            }
            assert!(
                run(&args(&input, artifact)).is_err(),
                "accepted {layout} {case}"
            );
            let summary = fs::read_to_string(out.join("shards-summary.txt"))?;
            assert!(summary.contains("verification rejected at attempt 2"));
            if case == "unselected list" {
                assert!(summary.contains("workspace tests listed: 0\n"), "{summary}");
            }
            for name in ["junit.xml", "run-context.txt"] {
                assert!(
                    !out.join(name).try_exists()?,
                    "stale {name}: {layout} {case}"
                );
            }
            fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}

#[test]
fn singleton_direct_and_nested_layouts_preserve_attempt_and_command_modes() -> Result<(), String> {
    for nested in [false, true] {
        for all_features in [false, true] {
            let root = crate::tests::temp_dir("singleton-layout-mode");
            let (flat, mut options) = complete_singleton(&root, 2, all_features)?;
            if !nested {
                for entry in fs::read_dir(&flat).map_err(|err| err.to_string())? {
                    let entry = entry.map_err(|err| err.to_string())?;
                    fs::rename(entry.path(), options.dir.join(entry.file_name()))
                        .map_err(|err| err.to_string())?;
                }
                fs::remove_dir_all(root.join("in/nextest")).map_err(|err| err.to_string())?;
            }
            options.attempt = "3".to_string();
            let outcome = verify(&options, Ok(attempt_blobs()));
            assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
            assert!(
                outcome
                    .context
                    .lines()
                    .any(|line| line == "verified_attempts=2")
            );
            assert!(outcome.summary.contains("junit tests 1 (attempt 2)"));
            options.all_features = !all_features;
            let wrong = verify(&options, Ok(attempt_blobs()));
            assert!(
                wrong
                    .problems
                    .iter()
                    .any(|why| why.contains("run-context command")),
                "{:?}",
                wrong.problems
            );
            fs::remove_dir_all(root).map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

#[test]
fn singleton_other_partition_does_not_supply_first_shard_or_full_list() -> Result<(), String> {
    let root = crate::tests::temp_dir("singleton-second-shard");
    flatten_attempt(&root, 2, 1)?;
    let outcome = verify(&attempt_options(&root, 1), Ok(attempt_blobs()));
    assert!(
        outcome
            .summary
            .contains("shard 2: listed 1, junit tests 1 (attempt 1)")
    );
    assert!(
        outcome
            .problems
            .iter()
            .any(|why| why.contains("shard 1: artifact is missing"))
    );
    assert!(
        outcome
            .problems
            .iter()
            .any(|why| why.contains("full workspace list: list-all.txt is missing"))
    );
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

#[test]
fn singleton_archive_members_are_not_outer_artifact_directories() -> Result<(), String> {
    let root = crate::tests::temp_dir("singleton-internal-artifact-name");
    let (flat, options) = complete_singleton(&root, 1, false)?;
    fs::write(
        options.dir.join("diagnostic-nextest-shard-note.txt"),
        "retained diagnostic\n",
    )
    .map_err(|err| err.to_string())?;
    // Only immediate directories represent the download action's named layout.
    // Deeper directories retain archive-internal names even when those match.
    fs::rename(&flat, flat.with_file_name("internal-nextest-shard-1-1"))
        .map_err(|err| err.to_string())?;
    let outcome = verify(&options, Ok(attempt_blobs()));
    assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
    assert_eq!(parse_junit(&outcome.junit)?.identities, ["b1 case"]);
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

#[test]
fn singleton_discovery_refuses_noncanonical_or_ambiguous_identity() -> Result<(), String> {
    for (from, to) in [
        ("run_attempt=1", "run_attempt=0"),
        ("run_attempt=1", "run_attempt=2"),
        ("run_attempt=1", "run_attempt=01"),
        ("run_attempt=1", "run_attempt=+1"),
        ("run_attempt=1", "run_attempt=4294967296"),
        ("run_attempt=1", "run_attempt=1 "),
        ("run_attempt=1", " run_attempt=1"),
        ("run_attempt=1", "run_attempt=1\nrun_attempt=1"),
        ("run_attempt=1", "missing_attempt=1"),
        ("shard=1/1", "shard=01/1"),
        ("shard=1/1", "shard=1/01"),
        ("shard=1/1", "shard=0/1"),
        ("shard=1/1", "shard=2/1"),
        ("shard=1/1", "shard=1/2"),
        ("shard=1/1", "shard=1"),
        ("shard=1/1", "shard=1/1\nshard=1/1"),
        ("shard=1/1", "missing_shard=1/1"),
    ] {
        let root = crate::tests::temp_dir("singleton-invalid-identity");
        let (flat, options) = complete_singleton(&root, 1, false)?;
        let path = flat.join("run-context.txt");
        let before = fs::read_to_string(&path).map_err(|err| err.to_string())?;
        assert!(before.contains(from));
        assert!(verify(&options, Ok(attempt_blobs())).problems.is_empty());
        fs::write(path, before.replace(from, to)).map_err(|err| err.to_string())?;
        assert!(singleton_shard(&options).is_err(), "accepted {to}");
        assert!(
            !verify(&options, Ok(attempt_blobs())).problems.is_empty(),
            "accepted {to}"
        );
        fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[test]
fn singleton_layout_cannot_hide_mixed_named_or_duplicate_members() -> Result<(), String> {
    for member in [
        "run-context.txt",
        "junit.xml",
        "list-1.txt",
        "shard-1.status",
    ] {
        let root = crate::tests::temp_dir("singleton-duplicate-member");
        let (flat, options) = complete_singleton(&root, 1, false)?;
        let extra = options.dir.join("another-member");
        fs::create_dir(&extra).map_err(|err| err.to_string())?;
        fs::copy(flat.join(member), extra.join(member)).map_err(|err| err.to_string())?;
        let outcome = verify(&options, Ok(attempt_blobs()));
        assert!(!outcome.problems.is_empty(), "accepted duplicate {member}");
        assert!(
            outcome
                .problems
                .iter()
                .any(|why| why.contains("ambiguous") || why.contains("run contexts"))
        );
        fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    }
    for prefix in ["integration", "wrong-prefix"] {
        let root = crate::tests::temp_dir("singleton-mixed-layout");
        let (_, mut options) = complete_singleton(&root, 1, false)?;
        let named = options.dir.join(format!("{prefix}-nextest-shard-1-2"));
        fs::create_dir(&named).map_err(|err| err.to_string())?;
        fs::write(named.join("shard-1.status"), "100\n").map_err(|err| err.to_string())?;
        options.attempt = "2".to_string();
        assert!(singleton_shard(&options).err().is_some());
        let outcome = verify(&options, Ok(attempt_blobs()));
        assert!(
            outcome
                .problems
                .iter()
                .any(|why| why.contains("mixed singleton")),
            "{:?}",
            outcome.problems
        );
        fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    }
    let root = crate::tests::temp_dir("singleton-wrong-prefix");
    let dir = put_attempt(&root, 1, 1)?;
    fs::rename(dir, root.join("in/wrong-prefix-nextest-shard-1-1"))
        .map_err(|err| err.to_string())?;
    let options = attempt_options(&root, 1);
    assert!(singleton_shard(&options)?.is_none());
    assert!(
        verify(&options, Ok(attempt_blobs()))
            .problems
            .iter()
            .any(|why| why.contains("shard 1: artifact is missing"))
    );
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

#[test]
fn singleton_receipts_still_reach_every_existing_validation_boundary() -> Result<(), String> {
    for all_features in [false, true] {
        for (name, from, to, expected) in [
            (
                "run-context.txt",
                "repository=o/r",
                "repository=wrong/r",
                "run-context repository",
            ),
            (
                "run-context.txt",
                "checkout_sha=",
                "wrong_sha=",
                "run-context has no checkout_sha",
            ),
            (
                "run-context.txt",
                "run_id=7",
                "run_id=8",
                "run-context run_id",
            ),
            (
                "run-context.txt",
                "profile=ci",
                "profile=default",
                "run-context profile",
            ),
            (
                "run-context.txt",
                "nextest_exit=0",
                "nextest_exit=100",
                "run-context nextest_exit",
            ),
            (
                "run-context.txt",
                "run_id=7",
                "run_id=7\nrun_id=7",
                "duplicate key",
            ),
            (
                "run-context.txt",
                "1111111111111111111111111111111111111111",
                "ffffffffffffffffffffffffffffffffffffffff",
                "input blob",
            ),
            ("shard-1.status", "0", "100", "nextest status"),
            ("junit.xml", "tests='1'", "tests='2'", "declares"),
            ("list-1.txt", "b1 case", "b1 different", "partition list"),
            (
                "list-all.txt",
                "b1 case",
                "b2 missing",
                "missing from shards",
            ),
        ] {
            let root = crate::tests::temp_dir("singleton-invalid-payload");
            let (flat, options) = complete_singleton(&root, 1, all_features)?;
            assert!(verify(&options, Ok(attempt_blobs())).problems.is_empty());
            let path = flat.join(name);
            let before = fs::read_to_string(&path).map_err(|err| err.to_string())?;
            assert!(before.contains(from), "missing stimulus {name}: {from}");
            fs::write(path, before.replace(from, to)).map_err(|err| err.to_string())?;
            assert_eq!(
                singleton_shard(&options)?,
                Some((1, 1)),
                "did not reach payload check"
            );
            let outcome = verify(&options, Ok(attempt_blobs()));
            assert!(
                outcome.problems.iter().any(|why| why.contains(expected)),
                "{name} {to}: {:?}",
                outcome.problems
            );
            fs::remove_dir_all(root).map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

#[test]
fn singleton_receipt_byte_limits_include_exactly_the_last_byte() -> Result<(), String> {
    let root = crate::tests::temp_dir("singleton-receipt-byte-limits");
    println!("Using temporary directory: {root:?}");
    let (dir, options) = complete_singleton(&root, 1, false)?;
    for (name, limit) in [
        ("shard-1.status", 4),
        ("run-context.txt", 8 * 1024),
        ("list-1.txt", 16 * 1024 * 1024),
        ("list-all.txt", 16 * 1024 * 1024),
        ("junit.xml", 32 * 1024 * 1024),
    ] {
        let path = dir.join(name);
        let original = fs::read_to_string(&path).map_err(|err| err.to_string())?;
        // A leading blank line preserves these fixture identities and XML.
        let mut padded = format!("{}\n{original}", " ".repeat(limit - original.len() - 1));
        write(&path, &padded)?;
        let accepted = verify(&options, Ok(attempt_blobs()));
        assert!(
            accepted.problems.is_empty(),
            "{name}: {:?}",
            accepted.problems
        );
        padded.push(' ');
        write(&path, &padded)?;
        let refused = verify(&options, Ok(attempt_blobs()));
        let why = if name == "run-context.txt" {
            "cannot read singleton run context".to_string()
        } else {
            format!("cannot read {name}")
        };
        let expected = format!("{why}: receipt exceeds {limit} bytes");
        assert!(
            refused.problems.iter().any(|p| p.contains(&expected)),
            "{name}: {:?}",
            refused.problems
        );
        fs::write(path, original).map_err(|err| err.to_string())?;
    }
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

#[test]
fn packed_producer_requires_retained_files_from_this_subject() -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let root = crate::tests::temp_dir("packed-native-producer");
    let options = Options {
        dir: root.clone(),
        require_native_list_supervision: true,
        by_target_kind: false,
        check_covered_by: false,
        producer_id: Some("a".repeat(64)),
        plan_digest: Some("e".repeat(64)),
        ..attempt_options(&root, 2)
    };
    let units = r#"[{"package_id":"pkg","executable":"/target/test","profile":{"test":true},"fresh":false}]"#;
    let bins = r#"{"rust-binaries":{"suite":{"binary-id":"suite","package-id":"pkg","binary-path":"/target/test"}}}"#;
    fs::write(root.join("binaries.json"), bins).map_err(|e| e.to_string())?;
    let units_file = root.join("compiler-artifacts.json");
    let manifest_file = root.join("producer.json");
    let graph = root.join("cargo.json");
    fs::write(&graph, "{}").map_err(|e| e.to_string())?;
    let sha = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let mut manifest = serde_json::json!({
        "subject": {"repository": options.repository, "run": options.run_id,
                    "build_settings":{"RIPR_LIB_TEST_AREAS":""},
                    "attempt": options.attempt, "checkout": options.sha, "plan_digest": options.plan_digest},
        "ripr_library_cfgs": [],
        "cli":"/target/debug/ripr",
        "package_cli": {
            "cargo_argv":["build","--locked","--offline","-p","ripr","--bin","ripr","--message-format=json-render-diagnostics"],
            "cargo_exit":0, "sha256":"c".repeat(64),
            "units":[{"target":{"name":"ripr"},"executable":"/target/debug/ripr","profile":{"test":false},"fresh":true}]
        },
        "compiler_artifacts_sha256": sha(units.as_bytes()),
        "files": {
            "target/nextest/ci/prepared/cargo.json": {"sha256":sha(b"{}")},
            "target/nextest/ci/prepared/binaries.json": {"sha256":sha(bins.as_bytes())},
            "/target/test": {"sha256":"d".repeat(64)},
        },
    });
    let verify = |pin: &str| {
        let mut problems = Vec::new();
        check_retained_producer(&root, pin, &options, &mut problems);
        problems.is_empty()
    };
    fs::write(&units_file, units).map_err(|e| e.to_string())?;
    fs::write(&manifest_file, manifest.to_string()).map_err(|e| e.to_string())?;
    let pin = sha(manifest.to_string().as_bytes());
    assert!(verify(&pin));
    assert!(!verify(&"e".repeat(64)));
    fs::write(&graph, "different").map_err(|e| e.to_string())?;
    assert!(!verify(&pin));
    fs::write(&graph, "{}").map_err(|e| e.to_string())?;
    let mut online = manifest.clone();
    let check = |value: &serde_json::Value| -> Result<bool, String> {
        let encoded = value.to_string();
        fs::write(&manifest_file, &encoded).map_err(|e| e.to_string())?;
        Ok(verify(&sha(encoded.as_bytes())))
    };
    let argv = online["package_cli"]["cargo_argv"]
        .as_array_mut()
        .ok_or("missing argv")?;
    argv.retain(|arg| arg != "--offline");
    assert!(!check(&online)?);
    for key in ["cargo_argv", "units", "cargo_exit", "sha256"] {
        let mut missing = manifest.clone();
        missing["package_cli"][key] = serde_json::Value::Null;
        assert!(!check(&missing)?);
    }
    for (areas, cfgs) in [("none", vec![]), ("", vec!["ripr_lib_test_skip=\"cli\""])] {
        let mut narrowed = manifest.clone();
        narrowed["subject"]["build_settings"]["RIPR_LIB_TEST_AREAS"] = areas.into();
        narrowed["ripr_library_cfgs"] = cfgs.into();
        assert!(!check(&narrowed)?);
    }
    // Recompute both pins: these refusals must come from the unit-to-binary
    // relation, not a stale outer hash. Fully cached native units still count.
    for (changed, accepted) in [
        (units.replace(r#""fresh":false"#, r#""fresh":true"#), true),
        ("[]".into(), false),
        ("not json".into(), false),
        (units.replace(r#""test":true"#, r#""test":false"#), false),
        (units.replace(r#""pkg""#, r#""other""#), false),
        (units.replace("/target/test", "/target/other"), false),
    ] {
        let mut bound = manifest.clone();
        bound["compiler_artifacts_sha256"] = sha(changed.as_bytes()).into();
        fs::write(&units_file, &changed).map_err(|e| e.to_string())?;
        assert_eq!(check(&bound)?, accepted, "{changed}");
    }
    fs::write(&manifest_file, manifest.to_string()).map_err(|e| e.to_string())?;
    fs::write(&units_file, units).map_err(|e| e.to_string())?;
    fs::write(root.join("binaries.json"), "{}").map_err(|e| e.to_string())?;
    assert!(!verify(&pin));
    fs::write(root.join("binaries.json"), bins).map_err(|e| e.to_string())?;
    fs::write(&units_file, "[]").map_err(|e| e.to_string())?;
    assert!(!verify(&pin));
    fs::remove_file(&units_file).map_err(|e| e.to_string())?;
    assert!(!verify(&pin));
    fs::write(&units_file, units).map_err(|e| e.to_string())?;
    manifest["subject"]["plan_digest"] = serde_json::json!("f".repeat(64));
    assert!(!check(&manifest)?);
    manifest["subject"]["plan_digest"] = serde_json::json!(options.plan_digest);
    manifest["subject"]["attempt"] = serde_json::json!("99");
    assert!(!check(&manifest)?);
    fs::remove_dir_all(root).map_err(|e| e.to_string())
}

#[test]
fn every_nextest_binary_requires_its_own_compiled_test_output() -> Result<(), String> {
    use serde_json::json;
    let binary =
        |id: &str, path: &str| json!({"binary-id":id, "package-id":"pkg", "binary-path":path});
    let inventory = json!({"rust-binaries":{
        "first":binary("first", "/target/a"), "second":binary("second", "/target/b")
    }})
    .to_string();
    let files =
        json!({"/target/a":{"sha256":"a".repeat(64)}, "/target/b":{"sha256":"b".repeat(64)}});
    let first = json!({"package_id":"pkg", "profile":{"test":true}, "fresh":true, "executable":"/target/a"});
    let second = json!({"package_id":"pkg", "profile":{"test":true}, "fresh":false, "executable":"/target/b"});
    let both = json!([first, second]).to_string();
    check_compiled_test_binaries(&both, &inventory, &files)?;
    let missing = json!({"rust-binaries":{"first":binary("first", "/target/a")}});
    assert!(check_compiled_test_binaries(&both, &missing.to_string(), &files).is_err());
    let duplicate = inventory.replace("/target/b", "/target/a");
    assert!(check_compiled_test_binaries(&both, &duplicate, &files).is_err());
    assert_eq!(
        check_compiled_test_binaries(&json!([first]).to_string(), &inventory, &files),
        Err("no matching Cargo test executable for second".into())
    );
    let mut missing_file = files.clone();
    missing_file["/target/b"]["sha256"] = json!(null);
    assert_eq!(
        check_compiled_test_binaries(&both, &inventory, &missing_file),
        Err("missing prepared file digest for second".into())
    );
    assert!(check_compiled_test_binaries(&both, r#"{"rust-binaries":{}}"#, &files).is_err());
    Ok(())
}
