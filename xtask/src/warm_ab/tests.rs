use super::judge::{Limits, Verdict, evidence_failure, judge, median};

#[test]
fn median_takes_the_middle_and_averages_an_even_pair() {
    assert_eq!(median(&[]), None);
    assert_eq!(median(&[7]), Some(7));
    assert_eq!(median(&[9, 1, 5]), Some(5));
    assert_eq!(median(&[4, 10, 2, 8]), Some(6));
}

#[test]
fn a_doubled_candidate_fails_and_an_equal_one_passes() {
    let limits = Limits::default();
    // The #10489 shape: about 31 s became about 64 s on the same tree.
    let slow = judge(
        &[31_000, 30_400, 31_900],
        &[63_800, 61_700, 64_000],
        &limits,
    );
    assert_eq!(slow.verdict, Verdict::Fail, "{}", slow.detail);
    assert!(slow.ratio.is_some_and(|ratio| ratio > 1.9));
    let same = judge(
        &[31_000, 30_400, 31_900],
        &[31_500, 30_900, 32_100],
        &limits,
    );
    assert_eq!(same.verdict, Verdict::Pass, "{}", same.detail);
}

#[test]
fn a_big_ratio_under_the_noise_floor_passes() {
    let judged = judge(&[400, 410, 390], &[1_000, 1_100, 900], &Limits::default());
    assert_eq!(judged.verdict, Verdict::Pass, "{}", judged.detail);
}

#[test]
fn the_ceiling_fails_even_when_the_baseline_is_as_slow() {
    let judged = judge(&[400_000], &[410_000], &Limits::default());
    assert_eq!(judged.verdict, Verdict::Fail);
    assert!(judged.detail.contains("ceiling"), "{}", judged.detail);
}

#[test]
fn a_side_without_samples_fails() {
    let judged = judge(&[], &[1_000], &Limits::default());
    assert_eq!(judged.verdict, Verdict::Fail);
    assert!(judged.ratio.is_none());
}

#[test]
fn one_sided_zero_findings_fail_on_either_side() {
    // 1/0: a fast empty candidate must not pass against a nonempty baseline.
    let cand_empty = evidence_failure(&[1, 1, 1], &[1, 0, 1]);
    assert!(cand_empty.is_some(), "candidate-side zero passed");
    assert!(
        cand_empty
            .as_deref()
            .unwrap_or_default()
            .contains("candidate"),
        "{cand_empty:?}"
    );
    // 0/1: the reciprocal one-sided zero fails too.
    let base_empty = evidence_failure(&[0, 1, 1], &[1, 1, 1]);
    assert!(base_empty.is_some(), "baseline-side zero passed");
    assert!(
        base_empty
            .as_deref()
            .unwrap_or_default()
            .contains("baseline"),
        "{base_empty:?}"
    );
}

#[test]
fn both_empty_and_healthy_finding_counts_are_judged_per_side() {
    assert!(evidence_failure(&[0], &[0]).is_some(), "both-empty passed");
    assert!(
        evidence_failure(&[], &[1]).is_some(),
        "no baseline counts passed"
    );
    assert!(
        evidence_failure(&[1], &[]).is_some(),
        "no candidate counts passed"
    );
    assert_eq!(evidence_failure(&[2, 1, 3], &[1, 1, 1]), None);
}

#[test]
fn a_missing_findings_field_is_rejected_not_counted_as_zero() {
    let healthy: serde_json::Value =
        serde_json::from_str("{\"findings\":[{\"id\":1}]}").unwrap_or_default();
    assert_eq!(super::findings_count(&healthy, "side"), Ok(1));
    let missing: serde_json::Value = serde_json::from_str("{\"other\":[]}").unwrap_or_default();
    assert_eq!(
        super::findings_count(&missing, "side"),
        Err("side report has no findings array".to_string())
    );
    let wrong_shape: serde_json::Value =
        serde_json::from_str("{\"findings\":3}").unwrap_or_default();
    assert_eq!(
        super::findings_count(&wrong_shape, "side"),
        Err("side report has no findings array".to_string())
    );
}

#[test]
fn nightly_subject_builds_use_one_explicit_compiler() {
    assert_eq!(super::nightly::BUILD_TOOLCHAIN, "+1.100.0");
}

#[test]
fn pins_parse_into_ids_and_commits_and_reject_unsafe_text() {
    use super::nightly::parse_pins;
    assert_eq!(
        parse_pins("xtask-tests=a58975de,product_rust=af8136f7"),
        Ok(vec![
            ("xtask-tests".to_string(), "a58975de".to_string()),
            ("product_rust".to_string(), "af8136f7".to_string())
        ])
    );
    for bad in [
        "",
        "noequals",
        "id=",
        "=abc",
        "id=--upload-pack=x",
        "id=abc;rm",
        "a/b=abc",
        "dup=abc,dup=def",
    ] {
        assert!(parse_pins(bad).is_err(), "{bad:?} should be rejected");
    }
}

#[test]
fn external_pins_resolve_against_the_scoreboard_corpus_and_never_skip_silently() {
    use super::nightly::{parse_external_ids, resolve_external};
    use crate::reports::dx_scoreboard::parse_config;

    assert_eq!(
        parse_external_ids("rust-analyzer,tokio,servo"),
        Ok(vec![
            "rust-analyzer".to_string(),
            "tokio".to_string(),
            "servo".to_string()
        ])
    );
    for bad in ["", ",", "a/b", "id;rm", "tokio,tokio", "--flag x"] {
        assert!(
            parse_external_ids(bad).is_err(),
            "{bad:?} should be rejected"
        );
    }

    let config = parse_config(
        "schema_version = \"ripr-dx-scoreboards-v1\"\n\
         [[corpus]]\nid = \"tokio\"\nurl = \"https://github.com/tokio-rs/tokio\"\n\
         sha = \"6470b5e4b8e943ad014383a5bf6a93ba415678a3\"\n",
    );
    let Ok(config) = config else {
        assert_eq!(config.err(), None, "the fixture config must parse");
        return;
    };
    let resolved = resolve_external(&["tokio".to_string()], &config.corpus);
    assert!(resolved.is_ok_and(|pins| pins.len() == 1));
    // Negative control: an id the corpus does not declare is an error. A gate
    // that timed nothing would pass for the wrong reason.
    let missing = resolve_external(&["servo".to_string()], &config.corpus);
    assert!(missing.is_err_and(|error| error.contains("not in the scoreboard corpus")));
}

#[test]
fn external_pins_need_a_nightly_plan_and_cannot_mix_with_direct_arguments() {
    use super::parse_args;
    let args = |text: &str| -> Vec<String> { text.split(' ').map(str::to_string).collect() };
    assert!(
        parse_args(&args("--external-pins tokio,servo"))
            .is_ok_and(|options| options.nightly.is_some())
    );
    let mixed = parse_args(&args("--external-pins tokio --baseline /bin/true"));
    assert!(mixed.is_err_and(|error| error.contains("do not combine")));
    let bad = parse_args(&args("--external-pins a/b"));
    assert!(bad.is_err_and(|error| error.contains("external pin")));
    // Both lists write `warm-ab-<id>.*`, so a shared id would overwrite evidence.
    let shared = parse_args(&args("--pins tokio=a58975de --external-pins tokio"));
    assert!(shared.is_err_and(|error| error.contains("both --pins and --external-pins")));
}

#[cfg(unix)]
#[test]
fn a_stalled_remote_times_out_at_its_deadline() {
    use super::nightly::git_within;
    use std::time::{Duration, Instant};
    let dir = std::env::temp_dir().join(format!("ripr-warm-ab-stall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(std::fs::create_dir_all(&dir).is_ok_and(|()| true));
    // The `ext` transport runs a command as the remote; `sleep` never speaks
    // the protocol, so the clone stalls until the deadline kills it.
    let started = Instant::now();
    let stalled = git_within(
        &[
            "-c",
            "protocol.ext.allow=always",
            "clone",
            "--quiet",
            "ext::sleep 60",
            "stalled",
        ],
        &dir,
        Duration::from_secs(2),
    );
    assert!(
        stalled.is_err_and(|error| error.contains("timed out")),
        "a stalled clone must fail as a timeout"
    );
    assert!(started.elapsed() < Duration::from_secs(30));
    // The primitive is not wedged by the kill. That the nightly loop moves on
    // to the next pin is the per-pin handler in `run_in`, which needs two
    // release builds and is not covered here.
    assert_eq!(
        git_within(&["--version"], &dir, Duration::from_secs(30)).map(|v| v.starts_with("git")),
        Ok(true)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

mod stub {
    use super::super::judge::Limits;
    use super::super::{build_packet, control_delay_ms, control_refusal, parse_args};
    use std::fs;
    use std::path::{Path, PathBuf};

    type TestResult = Result<(), String>;

    /// The stub's own file name. A host that resolves a program by its
    /// extension needs the extension, and the measured copy keeps it.
    fn stub_name(name: &str) -> String {
        if cfg!(windows) {
            format!("{name}.cmd")
        } else {
            name.to_string()
        }
    }

    fn stub(dir: &Path, name: &str, script: &str) -> Result<PathBuf, String> {
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let path = dir.join(stub_name(name));
        write_stub(&path, script)?;
        Ok(path)
    }

    /// The stub's body, written in the host's own command language.
    #[cfg(unix)]
    fn write_stub(path: &Path, body: &str) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, format!("#!/bin/sh\n{body}\n")).map_err(|error| error.to_string())?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    #[cfg(windows)]
    fn write_stub(path: &Path, body: &str) -> Result<(), String> {
        fs::write(path, format!("@echo off\r\n{body}\r\n")).map_err(|error| error.to_string())?;
        Ok(())
    }

    /// The command that prints a report, in the host's own command language.
    #[cfg(unix)]
    fn print_command(json: &str) -> String {
        format!("printf '%s' '{json}'")
    }

    #[cfg(windows)]
    fn print_command(json: &str) -> String {
        format!("echo {json}")
    }

    /// The command that ends the stub with a chosen exit code.
    #[cfg(unix)]
    fn exit_command(code: u8) -> String {
        format!("exit {code}")
    }

    #[cfg(windows)]
    fn exit_command(code: u8) -> String {
        format!("exit /b {code}")
    }

    const HEALTHY_JSON: &str = r#"{"findings":[{"id":1}]}"#;
    const EMPTY_JSON: &str = r#"{"findings":[]}"#;
    const MISSING_JSON: &str = r#"{"other":[]}"#;

    /// A report with one finding, as the real binary prints it.
    fn healthy() -> String {
        format!("{}\n{}", print_command(HEALTHY_JSON), exit_command(0))
    }

    /// A report with no findings.
    fn empty() -> String {
        format!("{}\n{}", print_command(EMPTY_JSON), exit_command(0))
    }

    /// A report with no findings array at all.
    fn missing() -> String {
        format!("{}\n{}", print_command(MISSING_JSON), exit_command(0))
    }

    fn packet_for(
        name: &str,
        base_script: &str,
        cand_script: &str,
    ) -> Result<super::super::Packet, String> {
        packet_with(name, base_script, cand_script, &[])
    }

    fn packet_with(
        name: &str,
        base_script: &str,
        cand_script: &str,
        extra: &[&str],
    ) -> Result<super::super::Packet, String> {
        let dir = std::env::temp_dir().join(format!("ripr-warm-ab-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let baseline = stub(&dir, "ripr-baseline", base_script)?;
        let candidate = stub(&dir, "ripr-candidate", cand_script)?;
        let tree = dir.join("tree");
        fs::create_dir_all(&tree).map_err(|error| error.to_string())?;
        let diff = dir.join("pin.diff");
        fs::write(&diff, "diff\n").map_err(|error| error.to_string())?;
        let args: Vec<String> = [
            "--baseline",
            &baseline.to_string_lossy(),
            "--candidate",
            &candidate.to_string_lossy(),
            "--tree",
            &tree.to_string_lossy(),
            "--diff",
            &diff.to_string_lossy(),
            "--pin",
            "stubpin",
            "--runs",
            "2",
            "--work",
            &dir.join("work").to_string_lossy(),
            "--out",
            &dir.join("out").to_string_lossy(),
        ]
        .iter()
        .chain(extra.iter())
        .map(|s| (*s).to_string())
        .collect();
        let options = parse_args(&args)?;
        let packet = build_packet(&options);
        let _ = fs::remove_dir_all(&dir);
        packet
    }

    #[test]
    fn a_fast_empty_candidate_cannot_pass_against_a_nonempty_baseline() -> TestResult {
        let packet = packet_for("cand-empty", &healthy(), &empty())?;
        assert!(!packet.passed, "1/0 candidate passed: {}", packet.detail);
        Ok(())
    }

    #[test]
    fn a_fast_empty_baseline_cannot_pass_against_a_nonempty_candidate() -> TestResult {
        let packet = packet_for("base-empty", &empty(), &healthy())?;
        assert!(!packet.passed, "0/1 baseline passed: {}", packet.detail);
        Ok(())
    }

    #[test]
    fn both_empty_reports_fail_and_healthy_reports_pass() -> TestResult {
        let both = packet_for("both-empty", &empty(), &empty())?;
        assert!(!both.passed, "0/0 passed: {}", both.detail);
        let healthy = packet_for("healthy", &healthy(), &healthy())?;
        assert!(healthy.passed, "healthy pair failed: {}", healthy.detail);
        Ok(())
    }

    /// The warm-output change needs a shell that can branch on a marker file,
    /// so it stays on the hosts that have one. The judge's own parity rule is
    /// checked on every host.
    #[cfg(unix)]
    #[test]
    fn final_pair_parity_cannot_hide_an_earlier_warm_output_change() -> TestResult {
        // Two timed pairs after the cold prime. Only the first candidate
        // warm run returns another finding with the same count.
        let change_once = r#"
if test -e "$RIPR_CACHE_DIR/cold" && ! test -e "$RIPR_CACHE_DIR/warm"; then
    touch "$RIPR_CACHE_DIR/warm"
    printf '%s' '{"findings":[{"id":2}]}'
else
    touch "$RIPR_CACHE_DIR/cold"
    printf '%s' '{"findings":[{"id":1}]}'
fi"#;
        let same = packet_for("all-warm-match", &healthy(), &healthy())?;
        assert!(same.all_warm_reports_identical && same.findings_identical);
        let changed = packet_for("one-warm-mismatch", &healthy(), &change_once)?;
        assert!(changed.passed && changed.findings_identical);
        assert!(!changed.all_warm_reports_identical);
        let value = serde_json::to_value(&changed).map_err(|error| error.to_string())?;
        let baseline = &value["baseline"]["warm_reports"];
        let candidate = &value["candidate"]["warm_reports"];
        let count = |reports: &serde_json::Value| reports.as_array().map(Vec::len);
        assert_eq!((count(baseline), count(candidate)), (Some(2), Some(2)));
        assert_eq!(baseline[0]["findings"], 1);
        assert_eq!(candidate[0]["findings"], 1);
        let original = "d4fc3f9b6037dcae1f870d2edcf9a4b50dc60d357943e4291e42ae14158ea6c0";
        let different = "20bb36634c7d56c478bb3445364e5d90d21be16a3f9146aa5eb4e73e4485c5d0";
        assert_eq!(baseline[0]["stdout_sha256"], original);
        assert_eq!(candidate[0]["stdout_sha256"], different);
        assert_eq!(baseline[1]["stdout_sha256"], original);
        assert_eq!(candidate[1], baseline[1]);
        assert_eq!(value["findings_identical"], true);
        assert_eq!(value["all_warm_reports_identical"], false);
        assert!(
            super::super::render_markdown(&changed)
                .contains("within every warm pair: **false**. Final pair: **true**")
        );
        Ok(())
    }

    #[test]
    fn a_candidate_report_missing_findings_is_rejected() {
        let error = packet_for("cand-missing", &healthy(), &missing())
            .err()
            .unwrap_or_default();
        assert!(
            error.contains("findings"),
            "missing candidate findings must be rejected naming findings: {error:?}"
        );
    }

    #[test]
    fn the_measured_copy_keeps_the_executable_extension() -> TestResult {
        let dir =
            std::env::temp_dir().join(format!("ripr-warm-ab-extension-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let named = dir.join("ripr-source.exe");
        fs::write(&named, b"binary").map_err(|error| error.to_string())?;
        let plain = dir.join("ripr-source");
        fs::write(&plain, b"binary").map_err(|error| error.to_string())?;
        let measured = |prepared: &super::super::Prepared| {
            prepared
                .binary
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        let named_copy = measured(&super::super::prepare(&named, "baseline", &dir)?);
        assert!(
            named_copy.ends_with(".exe"),
            "the measured copy lost its extension: {named_copy}"
        );
        let plain_copy = measured(&super::super::prepare(&plain, "candidate", &dir)?);
        assert_eq!(plain_copy, "ripr-candidate");
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    // The cold check primes each side's private cache. Only the warm checks
    // enter the ratio and noise-floor comparison (#12244). The marker file and
    // the sleep need a shell, so this stub stays on the hosts that have one.
    #[cfg(unix)]
    fn warm_check_stub(seconds: u8) -> String {
        format!(
            r#"set -eu
marker="${{RIPR_CACHE_DIR:?}}/warm-check-started"
if [ -f "$marker" ]; then
    command -p sleep {seconds}
else
    : > "$marker"
fi
{}"#,
            healthy()
        )
    }

    #[cfg(unix)]
    #[test]
    fn control_slowdown_fails_a_pin_at_1_6x_and_a_clean_run_passes_at_1_0x() -> TestResult {
        // A 1.6x control on a 4 s warm baseline clears the 2 s noise floor.
        let slow = warm_check_stub(4);
        let clean = packet_for("control-clean", &slow, &slow)?;
        assert!(clean.passed, "no control must pass: {}", clean.detail);
        assert!(clean.control_slowdown.is_none());
        let control = packet_with("control-1-6", &slow, &slow, &["--control-slowdown", "1.6"])?;
        assert!(
            !control.passed,
            "1.6x control passed (ratio {:?}): {}",
            control.ratio, control.detail
        );
        assert_eq!(control.control_slowdown, Some(1.6));

        let markdown = super::super::render_markdown(&control);
        let mut rows = markdown
            .lines()
            .skip_while(|line| !line.starts_with("|---"))
            .skip(1);
        for prefix in ["| baseline |", "| candidate |"] {
            assert!(
                rows.next().is_some_and(|row| row.starts_with(prefix)),
                "{markdown}"
            );
        }

        assert!(
            control.ratio.is_some_and(|ratio| ratio >= 1.55),
            "the injected ratio did not reach the judge: {:?}",
            control.ratio
        );
        Ok(())
    }

    #[test]
    fn control_slowdown_accepts_only_a_finite_ratio_above_one_and_at_most_ten() {
        for bad in ["1.0", "0.9", "11", "nan", "inf", "x"] {
            let args: Vec<String> = [
                "--baseline",
                "b",
                "--candidate",
                "c",
                "--tree",
                "t",
                "--diff",
                "d",
                "--control-slowdown",
                bad,
            ]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
            assert!(parse_args(&args).is_err(), "{bad} must be refused");
        }
    }

    #[test]
    fn the_control_targets_the_ratio_whatever_the_candidate_already_took() {
        // 4 s baseline at 1.6x targets 6.4 s: a 1 s candidate waits 5.4 s, one at
        // the baseline's speed waits 2.4 s, and one already past it waits nothing.
        assert_eq!(control_delay_ms(4000, 1000, 1.6), 5400);
        assert_eq!(control_delay_ms(4000, 4000, 1.6), 2400);
        assert_eq!(control_delay_ms(4000, 9000, 1.6), 0);
    }

    #[test]
    fn a_control_that_cannot_test_the_gate_is_refused() {
        let limits = Limits::default();
        let short = control_refusal(1900, 0, 1.6, &limits);
        assert!(
            short.is_some_and(|reason| reason.contains("inconclusive")),
            "a baseline whose control stays inside the noise floor must be refused"
        );
        let long = control_refusal(100_000, 0, 10.0, &limits);
        assert!(
            long.is_some_and(|reason| reason.contains("ceiling")),
            "a control past the ceiling must be refused"
        );
        // A raised ceiling must not lift the per-check deadline: 100 s at 10x
        // would otherwise sleep ~15 minutes outside check_once's 10-minute bound.
        let raised = Limits {
            ceiling_ms: 1_200_000,
            ..Limits::default()
        };
        let beyond_deadline = control_refusal(100_000, 0, 10.0, &raised);
        assert!(
            beyond_deadline.is_some_and(|reason| reason.contains("600000 ms bound")),
            "a raised ceiling must still be bounded by the per-check deadline"
        );
        assert!(control_refusal(4000, 1000, 1.6, &limits).is_none());
        // A candidate already at or past the target injects nothing, so no
        // control may be claimed for the run.
        let past = control_refusal(4000, 7000, 1.6, &limits);
        assert!(
            past.is_some_and(|reason| reason.contains("nothing would be injected")),
            "a candidate already past the target must be refused"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_fast_candidate_still_fails_the_control() -> TestResult {
        let slow = warm_check_stub(4);
        let fast = warm_check_stub(1);
        let control = packet_with("control-fast", &slow, &fast, &["--control-slowdown", "1.6"])?;
        assert!(!control.passed, "{}", control.detail);
        assert!(
            control.ratio.is_some_and(|ratio| ratio >= 1.55),
            "{:?}",
            control.ratio
        );
        Ok(())
    }
}
