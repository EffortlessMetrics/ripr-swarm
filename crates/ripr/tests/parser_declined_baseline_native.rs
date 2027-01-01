//! Native review-comments → gate → baseline controls for changed files nothing
//! was judged for: parser-declined, absent from the working tree, static-limited.
#![cfg(feature = "lang-rust")]
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "common/mod.rs"]
mod common;
use common::fixture_git::{fixture_git_ok, fixture_git_output};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = run_status(root, args)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "ripr {args:?}: {:?}\n{}\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}
fn read(root: &Path, name: &str) -> Result<serde_json::Value, String> {
    serde_json::from_slice(&std::fs::read(root.join(name)).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}
fn write(root: &Path, path: &str, contents: &str) -> Result<(), String> {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, contents).map_err(|e| e.to_string())
}
fn review_and_gate(root: &Path, base: &str, label: &str) -> Result<(), String> {
    let review = format!("{label}-review.json");
    let gate = format!("{label}-gate.json");
    let markdown = format!("{label}-gate.md");
    run(
        root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            base,
            "--head",
            "HEAD",
            "--out",
            &review,
        ],
    )?;
    run(
        root,
        &[
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            &review,
            "--mode",
            "acknowledgeable",
            "--out",
            &gate,
            "--out-md",
            &markdown,
        ],
    )
}

fn run_status(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| e.to_string())
}
fn init_fixture(root: &Path) -> Result<String, String> {
    fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
    write(
        root,
        "Cargo.toml",
        "[package]\nname=\"parser-proof\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
    )?;
    write(
        root,
        "src/lib.rs",
        "pub fn early(n: i32) -> bool { n > 10 }\n",
    )?;
    write(
        root,
        "tests/boundary.rs",
        "#[test] fn boundary() { assert!(parser_proof::early(10)); }\n",
    )?;
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(root, &["commit", "-qm", "base"])?;
    Ok(fixture_git_output(root, &["rev-parse", "HEAD"])?
        .trim()
        .to_owned())
}
fn temp_fixture(label: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    Ok(root)
}

/// #14485: `calibrated-gate` exists to stop a merge, so a changed file that
/// was never parsed (nothing judged for it) blocks there with exit 3, while
/// the same mode on a diff whose files all parsed is unchanged.
#[test]
fn calibrated_gate_blocks_a_changed_file_that_was_not_parsed() -> Result<(), String> {
    let root = temp_fixture("calibrated-declined")?;
    let _fixture = Fixture(root.clone());
    let base = init_fixture(&root)?;

    // Control: a parsed change with nothing to find is not blocked.
    write(&root, "src/lib.rs", "pub fn unrelated() {}\n")?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "parsed"])?;
    let gate_args = |review: &str, out: &'static str, md: &'static str| -> Vec<String> {
        [
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            review,
            "--mode",
            "calibrated-gate",
            "--baseline",
            "baseline.json",
            "--out",
            out,
            "--out-md",
            md,
        ]
        .map(String::from)
        .to_vec()
    };
    run(
        &root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            &base,
            "--head",
            "HEAD",
            "--out",
            "parsed-review.json",
        ],
    )?;
    // calibrated-gate requires an explicit baseline artifact; an empty one
    // taken from the clean parsed diff keeps the declined-file result free of
    // baseline effects.
    review_and_gate(&root, &base, "parsed-ack")?;
    run(
        &root,
        &[
            "baseline",
            "create",
            "--from",
            "parsed-ack-gate.json",
            "--out",
            "baseline.json",
        ],
    )?;
    let parsed_args = gate_args("parsed-review.json", "parsed-gate.json", "parsed-gate.md");
    let parsed = run_status(
        &root,
        &parsed_args.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    let parsed_gate = read(&root, "parsed-gate.json")?;
    assert_eq!(parsed.status.code(), Some(0), "{parsed_gate}");
    assert_eq!(parsed_gate["status"], "pass", "{parsed_gate}");

    // A file the parser declines: nothing is judged, so the mode blocks.
    let declined = format!(
        "pub fn early(n: i32) -> bool {{ n > 10 }}\npub fn deep() {{ {}{} }}\n",
        "{".repeat(400),
        "}".repeat(400)
    );
    write(&root, "src/lib.rs", &declined)?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "declined"])?;
    run(
        &root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            &base,
            "--head",
            "HEAD",
            "--out",
            "declined-review.json",
        ],
    )?;
    let declined_args = gate_args(
        "declined-review.json",
        "declined-gate.json",
        "declined-gate.md",
    );
    let blocked = run_status(
        &root,
        &declined_args.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    let blocked_gate = read(&root, "declined-gate.json")?;
    assert_eq!(blocked_gate["summary"]["evaluated"], 0, "{blocked_gate}");
    assert_eq!(blocked_gate["status"], "blocked", "{blocked_gate}");
    assert_eq!(blocked.status.code(), Some(3), "{blocked_gate}");
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert!(
        stderr.contains("a changed file was not parsed") && stderr.contains("src/lib.rs"),
        "{stderr}"
    );
    let warnings = blocked_gate["warnings"].to_string();
    assert!(
        warnings.contains("calibrated-gate blocks while a changed file was not parsed")
            && warnings.contains("parser_declined_files"),
        "{warnings}"
    );
    let markdown =
        std::fs::read_to_string(root.join("declined-gate.md")).map_err(|e| e.to_string())?;
    assert!(markdown.contains("Decision: blocked"), "{markdown}");
    // Replay both producer documents, each on the commit it was written for,
    // against the same candidate source and baseline.
    fixture_git_ok(&root, &["branch", "declined"])?;
    write(&root, "records.json", "[]")?;
    run(
        &root,
        &[
            "reports",
            "gap-ledger",
            "--records",
            "records.json",
            "--out",
            "ledger.json",
        ],
    )?;
    let mut malformed = read(&root, "declined-review.json")?;
    malformed["analysis_scope"]["parser_declined_files"] = serde_json::Value::Null;
    write(&root, "malformed-review.json", &malformed.to_string())?;
    for (review, code, status, commit) in [
        ("parsed-review.json", 0, "pass", "declined~1"),
        ("declined-review.json", 3, "blocked", "declined"),
        ("malformed-review.json", 3, "blocked", "declined"),
    ] {
        fixture_git_ok(&root, &["checkout", "-q", "--detach", commit])?;
        let mut args = gate_args(review, "combined.json", "combined.md");
        args.extend(["--gap-ledger".to_owned(), "ledger.json".to_owned()]);
        let result = run_status(&root, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
        let report = read(&root, "combined.json")?;
        assert_eq!(result.status.code(), Some(code), "{report}");
        assert_eq!(report["status"], status, "{report}");
        assert_eq!(report["analysis_scope"]["scope"], "gap_ledger_artifact");
        assert_eq!(report["summary"]["evaluated"], 0);
        if code == 3 {
            assert_eq!(
                report["analysis_scope"].get("parser_declined_files"),
                read(&root, review)?["analysis_scope"].get("parser_declined_files")
            );
            assert!(
                report["warnings"]
                    .to_string()
                    .contains("parser_declined_files")
            );
        } else {
            assert_eq!(report["warnings"], serde_json::json!([]));
        }
    }
    Ok(())
}

#[test]
fn parser_decline_keeps_native_baseline_debt() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-parser-declined-native-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let _fixture = Fixture(root.clone());
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname=\"parser-proof\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
    )?;
    write(
        &root,
        "src/lib.rs",
        "pub fn early(n: i32) -> bool { n > 10 }\n",
    )?;
    write(
        &root,
        "tests/boundary.rs",
        "#[test] fn boundary() { assert!(parser_proof::early(10)); }\n",
    )?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-qm", "base"])?;
    let base = fixture_git_output(&root, &["rev-parse", "HEAD"])?
        .trim()
        .to_owned();
    let shallow = "pub fn early(n: i32) -> bool { n >= 10 }\n";
    write(&root, "src/lib.rs", shallow)?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "shallow"])?;
    review_and_gate(&root, &base, "shallow")?;
    run(
        &root,
        &[
            "baseline",
            "create",
            "--from",
            "shallow-gate.json",
            "--out",
            "baseline.json",
        ],
    )?;
    let baseline = read(&root, "baseline.json")?;
    let identities = baseline["entries"]
        .as_array()
        .ok_or("missing baseline entries")?
        .iter()
        .map(|e| e["identity"].clone())
        .collect::<Vec<_>>();
    if identities.is_empty() {
        return Err("fixture captured no baseline debt".into());
    }
    write(&root, "src/lib.rs", "pub fn unrelated() {}\n")?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "fixed"])?;
    review_and_gate(&root, &base, "fixed")?;
    // #14082 control: every changed file parsed and nothing was found.
    let fixed_gate = read(&root, "fixed-gate.json")?;
    assert_eq!(fixed_gate["status"], "pass", "{fixed_gate}");
    assert_eq!(fixed_gate["warnings"], serde_json::json!([]));
    run(
        &root,
        &[
            "baseline",
            "diff",
            "--baseline",
            "baseline.json",
            "--current",
            "fixed-gate.json",
            "--out",
            "fixed-delta.json",
            "--out-md",
            "fixed-delta.md",
        ],
    )?;
    let fixed = read(&root, "fixed-delta.json")?;
    assert_eq!(
        fixed["delta"]["resolved"],
        identities.len() as u64,
        "{fixed}"
    );
    run(
        &root,
        &[
            "baseline",
            "update",
            "--baseline",
            "baseline.json",
            "--current",
            "fixed-gate.json",
            "--remove-resolved",
            "--out",
            "fixed-update.json",
        ],
    )?;
    assert_eq!(
        read(&root, "fixed-update.json")?["entries"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    let declined = format!(
        "{shallow}pub fn deep() {{ {}{} }}\n",
        "{".repeat(400),
        "}".repeat(400)
    );
    write(&root, "src/lib.rs", &declined)?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "declined"])?;
    review_and_gate(&root, &base, "declined")?;
    // #14082: nothing evaluated because the file was not parsed is not `pass`.
    let declined_gate = read(&root, "declined-gate.json")?;
    assert_eq!(declined_gate["summary"]["evaluated"], 0, "{declined_gate}");
    assert_eq!(declined_gate["status"], "advisory", "{declined_gate}");
    assert!(
        declined_gate["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("parser_declined_files") && w.contains("`src/lib.rs`")),
        "{declined_gate}"
    );
    let declined_markdown =
        std::fs::read_to_string(root.join("declined-gate.md")).map_err(|e| e.to_string())?;
    assert!(
        declined_markdown.contains("Decision: advisory")
            && declined_markdown.contains("## Warnings")
            && declined_markdown.contains("src/lib.rs"),
        "{declined_markdown}"
    );
    run(
        &root,
        &[
            "baseline",
            "diff",
            "--baseline",
            "baseline.json",
            "--current",
            "declined-gate.json",
            "--out",
            "declined-delta.json",
            "--out-md",
            "declined-delta.md",
        ],
    )?;
    let delta = read(&root, "declined-delta.json")?;
    assert_eq!(
        delta["analysis_scope"]["parser_declined_files"],
        serde_json::json!(["src/lib.rs"])
    );
    assert_eq!(delta["delta"]["resolved"], 0);
    assert_eq!(
        delta["delta"]["stale_baseline_entry"],
        identities.len() as u64
    );
    let items = delta["items"].as_array().ok_or("missing delta items")?;
    assert_eq!(items.len(), identities.len());
    assert!(items.iter().all(|item| {
        item["not_evaluated_reason"]
            .as_str()
            .is_some_and(|s| s.contains("not parsed"))
    }));
    run(
        &root,
        &[
            "baseline",
            "update",
            "--baseline",
            "baseline.json",
            "--current",
            "declined-gate.json",
            "--remove-resolved",
            "--out",
            "declined-update.json",
        ],
    )?;
    let updated = read(&root, "declined-update.json")?;
    let retained = updated["entries"]
        .as_array()
        .ok_or("missing retained entries")?
        .iter()
        .map(|e| e["identity"].clone())
        .collect::<Vec<_>>();
    assert_eq!(identities, retained);
    Ok(())
}

/// #14082: seams withheld as static limitations never become gate candidates,
/// so a decision that evaluated none of them must not read as `pass`.
#[test]
fn static_limited_seams_never_read_as_gate_pass() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-static-limited-gate-native-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let _fixture = Fixture(root.clone());
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname=\"limited-proof\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
    )?;
    let source = |operator: &str| {
        (0..4)
            .map(|i| {
                format!(
                    "pub fn f{i}(n: i32) -> bool {{ n {operator} {} }}\n",
                    i + 10
                )
            })
            .collect::<String>()
    };
    write(&root, "src/lib.rs", &source(">"))?;
    // Each owner is called, and nothing asserts on the result.
    write(
        &root,
        "tests/smoke.rs",
        &(0..4)
            .map(|i| format!("#[test] fn t{i}() {{ let _ = limited_proof::f{i}(1); }}\n"))
            .collect::<String>(),
    )?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-qm", "base"])?;
    let base = fixture_git_output(&root, &["rev-parse", "HEAD"])?
        .trim()
        .to_owned();
    write(&root, "src/lib.rs", &source(">="))?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "boundaries"])?;
    review_and_gate(&root, &base, "limited")?;

    // The fixture must really be the withheld case: the producer dropped
    // every changed seam as a static limitation and offered no candidate.
    let review = read(&root, "limited-review.json")?;
    let withheld = review["analysis_scope"]["static_limited_omitted_seams"]
        .as_u64()
        .ok_or_else(|| format!("no static-limited omission disclosed: {review}"))?;
    assert!(withheld >= 4, "{review}");
    assert_eq!(
        review["analysis_scope"]["omitted_by_policy"], withheld,
        "{review}"
    );

    let gate = read(&root, "limited-gate.json")?;
    // #13892: each withheld changed-scope gap is listed as a suppressed
    // decision, never as a blocking or advisory candidate.
    assert_eq!(gate["summary"]["evaluated"], withheld, "{gate}");
    assert_eq!(gate["summary"]["suppressed"], withheld, "{gate}");
    assert_eq!(gate["summary"]["blocking"], 0, "{gate}");
    assert_eq!(gate["status"], "advisory", "{gate}");
    assert_eq!(
        gate["analysis_scope"]["static_limited_omitted_seams"], withheld,
        "{gate}"
    );
    let expected = format!("static_limited_omitted_seams: {withheld} seam(s)");
    assert!(
        gate["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains(&expected)),
        "{gate}"
    );
    let markdown =
        std::fs::read_to_string(root.join("limited-gate.md")).map_err(|e| e.to_string())?;
    assert!(
        markdown.contains("Decision: advisory") && markdown.contains("## Warnings"),
        "{markdown}"
    );
    Ok(())
}

/// #17231: a changed file absent from the working tree the review read
/// (sparse checkout, local delete) yields zero comments because nothing was
/// read, so the gate must not read `pass`; `calibrated-gate` blocks it the way
/// it blocks a file the parser declined, with or without a gap ledger.
#[test]
fn a_changed_file_absent_from_the_worktree_never_reads_as_gate_pass() -> Result<(), String> {
    let root = temp_fixture("absent-changed")?;
    let _fixture = Fixture(root.clone());
    let base = init_fixture(&root)?;
    write(&root, "src/lib.rs", "pub fn unrelated() {}\n")?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "change"])?;
    let review = |out: &str| {
        run(
            &root,
            &[
                "review-comments",
                "--root",
                ".",
                "--base",
                &base,
                "--head",
                "HEAD",
                "--out",
                out,
            ],
        )
    };
    let gate = |review: &str, mode: &str, extra: &[&str]| {
        let mut args = vec![
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            review,
            "--mode",
            mode,
            "--out",
            "gate.json",
            "--out-md",
            "gate.md",
        ];
        args.extend_from_slice(extra);
        let output = run_status(&root, &args)?;
        Ok::<_, String>((output, read(&root, "gate.json")?))
    };

    // Control: the same change with the file present is a clean pass, and its
    // decision is the empty baseline calibrated-gate needs.
    review("present-review.json")?;
    let (present, present_gate) = gate("present-review.json", "acknowledgeable", &[])?;
    assert_eq!(present.status.code(), Some(0), "{present_gate}");
    assert_eq!(present_gate["status"], "pass", "{present_gate}");
    std::fs::copy(root.join("gate.json"), root.join("present-gate.json"))
        .map_err(|e| e.to_string())?;
    run(
        &root,
        &[
            "baseline",
            "create",
            "--from",
            "present-gate.json",
            "--out",
            "baseline.json",
        ],
    )?;

    // The committed change, deleted locally: the producer discloses it and
    // has no comment to give.
    std::fs::remove_file(root.join("src/lib.rs")).map_err(|e| e.to_string())?;
    review("absent-review.json")?;
    let absent_review = read(&root, "absent-review.json")?;
    assert_eq!(
        absent_review["analysis_scope"]["absent_changed_files"],
        serde_json::json!(["src/lib.rs"]),
        "{absent_review}"
    );
    assert_eq!(
        absent_review["comments"],
        serde_json::json!([]),
        "{absent_review}"
    );

    let (advisory, advisory_gate) = gate("absent-review.json", "acknowledgeable", &[])?;
    assert_eq!(advisory_gate["status"], "advisory", "{advisory_gate}");
    assert_eq!(advisory_gate["summary"]["evaluated"], 0, "{advisory_gate}");
    assert_ne!(advisory.status.code(), Some(3), "{advisory_gate}");
    let warnings = advisory_gate["warnings"].to_string();
    assert!(
        warnings.contains("absent_changed_files") && warnings.contains("src/lib.rs"),
        "{warnings}"
    );
    let markdown = std::fs::read_to_string(root.join("gate.md")).map_err(|e| e.to_string())?;
    assert!(markdown.contains("absent_changed_files"), "{markdown}");

    let calibrated = ["--baseline", "baseline.json"];
    let (blocked, blocked_gate) = gate("absent-review.json", "calibrated-gate", &calibrated)?;
    assert_eq!(blocked_gate["status"], "blocked", "{blocked_gate}");
    assert_eq!(blocked.status.code(), Some(3), "{blocked_gate}");
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert!(
        stderr.contains("a changed file is absent from the working tree")
            && stderr.contains("src/lib.rs"),
        "{stderr}"
    );

    // With a gap ledger the ledger owns candidates and coverage, but it cannot
    // have read the absent file either, so the disclosure is carried over.
    write(&root, "records.json", "[]")?;
    run(
        &root,
        &[
            "reports",
            "gap-ledger",
            "--records",
            "records.json",
            "--out",
            "ledger.json",
        ],
    )?;
    let with_ledger = ["--baseline", "baseline.json", "--gap-ledger", "ledger.json"];
    let (ledger_blocked, ledger_gate) =
        gate("absent-review.json", "calibrated-gate", &with_ledger)?;
    assert_eq!(ledger_blocked.status.code(), Some(3), "{ledger_gate}");
    assert_eq!(
        ledger_gate["analysis_scope"]["scope"],
        "gap_ledger_artifact"
    );
    assert_eq!(
        ledger_gate["analysis_scope"]["absent_changed_files"],
        serde_json::json!(["src/lib.rs"]),
        "{ledger_gate}"
    );
    let (ledger_clean, ledger_clean_gate) =
        gate("present-review.json", "calibrated-gate", &with_ledger)?;
    assert_eq!(ledger_clean.status.code(), Some(0), "{ledger_clean_gate}");
    assert_eq!(ledger_clean_gate["status"], "pass", "{ledger_clean_gate}");
    Ok(())
}

/// #21204: the review lists at most ten seams and the gate judges only what
/// is listed. When advisory seams fill the list, a new blocking gap ranked
/// below them gets no decision, so the run must not be silent about it: a
/// warning naming the count in the default mode (in the report and on
/// stderr), and a block in `calibrated-gate`.
///
/// Both ways a card reaches a changed line are covered: the gap's own line
/// changed (`n > 100` to `n >= 100`), and another line of its function changed
/// (`let limit = 100;` to `101`), where the card sits on that line instead.
#[test]
fn seams_cut_by_the_review_cap_never_leave_the_gate_silent() -> Result<(), String> {
    cap_cut_gap_is_disclosed(false)?;
    cap_cut_gap_is_disclosed(true)
}

fn cap_cut_gap_is_disclosed(edit_beside_the_gap: bool) -> Result<(), String> {
    let root = temp_fixture("cap-omitted")?;
    let _fixture = Fixture(root.clone());
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname=\"cap-proof\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
    )?;
    // Thirty owners, each pinned away from its boundary by its own test.
    // `moved` owners get an inclusive boundary; `touched` ones also get an
    // edit in their test, which keeps their gap advisory.
    let source = |moved: &[usize], touched: &[usize]| {
        (1..=30)
            .map(|i| {
                let is_moved = moved.contains(&i);
                let (limit, operator) = match (edit_beside_the_gap, is_moved) {
                    (true, true) => (101, ">"),
                    (false, true) => (100, ">="),
                    (_, false) => (100, ">"),
                };
                // The test edit that keeps a gap advisory goes where it does
                // not outrank the untouched gap: the test's header line when
                // the gap's own line changed, an assertion line otherwise.
                let (header_note, assert_note) =
                    match (touched.contains(&i), edit_beside_the_gap) {
                        (false, _) => ("", ""),
                        (true, false) => (" // touched", ""),
                        (true, true) => ("", " // touched"),
                    };
                format!(
                    "\npub fn fee{i:02}(amount: u64) -> u64 {{\n    let limit = {limit};\n    if amount {operator} limit {{ amount + 7 }} else {{ amount }}\n}}\n\n#[cfg(test)]\nmod fee{i:02}_tests {{\n    #[test]\n    fn fee{i:02}_extremes() {{{header_note}\n        assert_eq!(super::fee{i:02}(500), 507);{assert_note}\n        assert_eq!(super::fee{i:02}(5), 5);\n    }}\n}}\n"
                )
            })
            .collect::<String>()
    };
    write(&root, "src/lib.rs", &source(&[], &[]))?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-qm", "base"])?;
    let base = fixture_git_output(&root, &["rev-parse", "HEAD"])?
        .trim()
        .to_owned();
    let commit = |moved: &[usize], touched: &[usize], review: &str| -> Result<(), String> {
        write(&root, "src/lib.rs", &source(moved, touched))?;
        fixture_git_ok(&root, &["add", "src/lib.rs"])?;
        fixture_git_ok(&root, &["commit", "-qm", "change"])?;
        run(
            &root,
            &[
                "review-comments",
                "--root",
                ".",
                "--base",
                &base,
                "--head",
                "HEAD",
                "--out",
                review,
            ],
        )
    };
    let gate = |review: &str, mode: &str, extra: &[&str]| {
        let mut args = vec![
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            review,
            "--mode",
            mode,
            "--out",
            "gate.json",
            "--out-md",
            "gate.md",
        ];
        args.extend_from_slice(extra);
        let output = run_status(&root, &args)?;
        Ok::<_, String>((output, read(&root, "gate.json")?))
    };

    // Control: the gap alone is listed and blocks, and the seams the cap
    // drops there are stated to be off the changed lines, so no warning.
    commit(&[30], &[], "alone-review.json")?;
    let alone_review = read(&root, "alone-review.json")?;
    assert!(
        alone_review["analysis_scope"]["cap_omitted_seams"].as_u64() > Some(0),
        "{alone_review}"
    );
    assert_eq!(
        alone_review["analysis_scope"]["cap_omitted_seams_may_include_changed_lines"], false,
        "{alone_review}"
    );
    let (alone, alone_gate) = gate("alone-review.json", "acknowledgeable", &[])?;
    assert_eq!(alone.status.code(), Some(3), "{alone_gate}");
    assert_eq!(alone_gate["summary"]["blocking"], 1, "{alone_gate}");
    assert!(alone_gate.to_string().contains("fee30"), "{alone_gate}");
    assert!(
        !alone_gate["warnings"]
            .to_string()
            .contains("cap_omitted_seams"),
        "{alone_gate}"
    );
    assert!(
        !String::from_utf8_lossy(&alone.stderr).contains("cap_omitted_seams"),
        "{}",
        String::from_utf8_lossy(&alone.stderr)
    );

    // The same gap behind thirteen advisory ones: the cap cuts it.
    let advisory = (1..=13).collect::<Vec<_>>();
    let mut moved = advisory.clone();
    moved.push(30);
    commit(&moved, &advisory, "capped-review.json")?;
    let capped_review = read(&root, "capped-review.json")?;
    let omitted = capped_review["analysis_scope"]["cap_omitted_seams"]
        .as_u64()
        .ok_or_else(|| format!("no cap omission disclosed: {capped_review}"))?;
    assert!(omitted >= 4, "{capped_review}");
    assert_eq!(
        capped_review["analysis_scope"]["cap_omitted_seams_may_include_changed_lines"], true,
        "{capped_review}"
    );
    let (capped, capped_gate) = gate("capped-review.json", "acknowledgeable", &[])?;
    // The fixture must really be the hidden case: the gap has no decision.
    assert_eq!(capped_gate["summary"]["blocking"], 0, "{capped_gate}");
    assert!(
        !capped_gate["decisions"].to_string().contains("fee30"),
        "{capped_gate}"
    );
    assert_eq!(capped_gate["status"], "advisory", "{capped_gate}");
    assert_eq!(capped.status.code(), Some(0), "{capped_gate}");
    let expected = format!("cap_omitted_seams: {omitted} seam(s)");
    assert!(
        capped_gate["warnings"].to_string().contains(&expected),
        "{capped_gate}"
    );
    let stderr = String::from_utf8_lossy(&capped.stderr);
    assert!(
        stderr.contains(&expected) && stderr.contains("split the change"),
        "{stderr}"
    );
    let markdown = std::fs::read_to_string(root.join("gate.md")).map_err(|e| e.to_string())?;
    assert!(
        markdown.contains("## Warnings") && markdown.contains(&expected),
        "{markdown}"
    );

    // calibrated-gate exists to stop a merge, so unjudged changed-line seams
    // block there. Every listed gap is in the baseline, so the cap is the
    // only reason.
    std::fs::copy(root.join("gate.json"), root.join("capped-gate.json"))
        .map_err(|e| e.to_string())?;
    run(
        &root,
        &[
            "baseline",
            "create",
            "--from",
            "capped-gate.json",
            "--out",
            "baseline.json",
        ],
    )?;
    let calibrated = ["--baseline", "baseline.json"];
    let (blocked, blocked_gate) = gate("capped-review.json", "calibrated-gate", &calibrated)?;
    assert_eq!(blocked_gate["summary"]["blocking"], 0, "{blocked_gate}");
    assert_eq!(blocked_gate["status"], "blocked", "{blocked_gate}");
    assert_eq!(blocked.status.code(), Some(3), "{blocked_gate}");
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert!(
        stderr.contains(
            "the review cap may have left seams in the changed code out of the gate input"
        ) && stderr.contains(&expected),
        "{stderr}"
    );
    assert_eq!(stderr.matches(&expected).count(), 1, "{stderr}");
    // baseline-check blocks only new debt, so the cap stays a warning there.
    let (baselined, baselined_gate) = gate("capped-review.json", "baseline-check", &calibrated)?;
    assert_eq!(baselined.status.code(), Some(0), "{baselined_gate}");
    assert_eq!(baselined_gate["status"], "advisory", "{baselined_gate}");
    assert!(
        baselined_gate["warnings"].to_string().contains(&expected),
        "{baselined_gate}"
    );
    // The control keeps its verdict in calibrated-gate too: no cap block.
    // Without calibration evidence its one new gap stays advisory there.
    let (clear, clear_gate) = gate("alone-review.json", "calibrated-gate", &calibrated)?;
    assert!(
        !clear_gate["warnings"].to_string().contains("review cap"),
        "{clear_gate}"
    );
    assert_eq!(clear_gate["status"], "advisory", "{clear_gate}");
    assert_eq!(clear.status.code(), Some(0), "{clear_gate}");

    // An empty gap ledger decides nothing, so the findings are still judged
    // from the capped review and its cap still blocks (#21681).
    write(&root, "empty-ledger.json", r#"{"gap_records": []}"#)?;
    let beside_empty = [
        "--baseline",
        "baseline.json",
        "--gap-ledger",
        "empty-ledger.json",
    ];
    let (empty, empty_gate) = gate("capped-review.json", "calibrated-gate", &beside_empty)?;
    assert_eq!(
        empty_gate["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{empty_gate}"
    );
    assert!(
        empty_gate["warnings"].to_string().contains(&expected),
        "{empty_gate}"
    );
    assert_eq!(empty_gate["status"], "blocked", "{empty_gate}");
    assert_eq!(empty.status.code(), Some(3), "{empty_gate}");

    // A ledger that decides every finding of the review is not cut by the
    // review cap, so the review's count is not carried into that decision.
    let review: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("capped-review.json")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let records: Vec<serde_json::Value> = ["comments", "summary_only", "suppressed"]
        .iter()
        .filter_map(|list| review[*list].as_array())
        .flatten()
        .enumerate()
        .map(|(index, finding)| {
            serde_json::json!({
                "gap_id": format!("gap:decided:{index}"),
                "seam_id": finding["seam_id"],
                "canonical_gap_id": finding["canonical_gap_id"],
                "policy_state": "suppressed"
            })
        })
        .collect();
    assert!(!records.is_empty(), "{review}");
    write(
        &root,
        "ledger.json",
        &serde_json::json!({ "gap_records": records }).to_string(),
    )?;
    let with_ledger = ["--baseline", "baseline.json", "--gap-ledger", "ledger.json"];
    let (ledger, ledger_gate) = gate("capped-review.json", "calibrated-gate", &with_ledger)?;
    assert_eq!(
        ledger_gate["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{ledger_gate}"
    );
    assert!(
        !ledger_gate["warnings"].to_string().contains("review cap"),
        "{ledger_gate}"
    );
    assert_eq!(ledger.status.code(), Some(0), "{ledger_gate}");
    assert!(
        !String::from_utf8_lossy(&ledger.stderr).contains("cap_omitted_seams"),
        "{}",
        String::from_utf8_lossy(&ledger.stderr)
    );
    Ok(())
}
