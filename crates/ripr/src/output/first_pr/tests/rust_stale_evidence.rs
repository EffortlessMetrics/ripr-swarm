//! #21572: Rust evidence older than the edit it asked for is stale.

use super::*;
use std::time::SystemTime;

const TEST_FILE: &str = "tests/pricing.rs";

/// Seconds after a fixed start, so that every file's age is explicit.
fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + seconds)
}

fn set_mtime(path: &Path, seconds: u64) -> Result<(), String> {
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(at(seconds)))
        .map_err(|err| format!("set mtime {}: {err}", path.display()))
}

/// A repository whose changed source and named test were written at 10.
fn repo_with_sources(name: &str) -> Result<PathBuf, String> {
    let repo = temp_repo(name)?;
    for file in ["src/pricing.rs", TEST_FILE] {
        let path = repo.join(file);
        let parent = path.parent().ok_or("a source file has a parent")?;
        fs::create_dir_all(parent).map_err(|err| format!("mkdir {file}: {err}"))?;
        fs::write(&path, "// source\n").map_err(|err| format!("write {file}: {err}"))?;
        set_mtime(&path, 10)?;
    }
    Ok(repo)
}

fn selected(repo: &Path, options: &FirstPrOptions) -> Result<Value, String> {
    write_first_pr(repo, options)?;
    let packet = read_packet(&repo.join(DEFAULT_OUT_DIR).join(START_HERE_JSON))?;
    Ok(packet["selected"].clone())
}

#[test]
fn rust_review_cards_older_than_the_named_test_edit_are_stale() -> Result<(), String> {
    let repo = repo_with_sources("first-pr-rust-stale-cards")?;
    write_no_top_gap_ledger(&repo)?;
    let cards = repo.join(DEFAULT_REVIEW_COMMENTS);
    write_json(
        &cards,
        review_comments_report(vec![review_card("seam-b", Some(CARD_REPAIR_COMMAND))]),
    )?;
    set_mtime(&cards, 20)?;
    let options = FirstPrOptions::default();
    assert_eq!(selected(&repo, &options)?["state"], "top_gap");

    set_mtime(&repo.join(TEST_FILE), 30)?;
    let stale = selected(&repo, &options)?;
    assert_eq!(stale["state"], "stale_artifact", "{stale}");
    let message = stale["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("predate the last edit to `tests/pricing.rs`"),
        "{stale}"
    );
    let next = stale["next_command"].as_str().unwrap_or_default();
    assert!(next.starts_with("ripr review-comments --root "), "{stale}");
    assert!(!next.contains("--gap-ledger"), "{stale}");
    assert!(stale.get("repair_command").is_none(), "{stale}");
    check_blocked_packet_is_current(&repo, &options)?;

    // Following the command rewrites the cards, so first-pr reads them again.
    set_mtime(&cards, 40)?;
    assert_eq!(selected(&repo, &options)?["state"], "top_gap");
    cleanup(&repo)
}

/// Cards for a revision that is not checked out describe other files than the
/// worktree's, so a worktree edit says nothing about them.
#[test]
fn rust_review_cards_for_another_revision_are_not_stale_after_an_edit() -> Result<(), String> {
    let repo = repo_with_sources("first-pr-rust-other-revision-cards")?;
    run_git_setup(&repo, &["add", "src/pricing.rs", TEST_FILE])?;
    run_git_setup(&repo, &["commit", "-m", "later work"])?;
    write_no_top_gap_ledger(&repo)?;
    let cards = repo.join(DEFAULT_REVIEW_COMMENTS);
    let mut report = review_comments_report(vec![review_card("seam-b", Some(CARD_REPAIR_COMMAND))]);
    report["head"] = json!("origin/main");
    write_json(&cards, report)?;
    set_mtime(&cards, 20)?;
    set_mtime(&repo.join(TEST_FILE), 30)?;
    let options = FirstPrOptions {
        head: "origin/main".to_string(),
        ..FirstPrOptions::default()
    };
    let current = selected(&repo, &options)?;
    assert_eq!(current["state"], "top_gap", "{current}");
    cleanup(&repo)
}

/// The ledger is only as fresh as the repo-exposure report it was built from:
/// rebuilding it alone after the edit would repeat the finished repair.
#[test]
fn rust_ledger_is_as_old_as_the_exposure_report_it_names() -> Result<(), String> {
    let repo = repo_with_sources("first-pr-rust-stale-ledger")?;
    let exposure = repo.join(DEFAULT_REPO_EXPOSURE);
    write_json(&exposure, json!({}))?;
    set_mtime(&exposure, 20)?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    let mut contents = ledger_with_repairable_gap();
    contents["inputs"] = json!({"source_kind": "repo_exposure", "records": DEFAULT_REPO_EXPOSURE});
    write_json(&ledger, contents)?;
    set_mtime(&ledger, 20)?;
    let options = FirstPrOptions::default();
    assert_eq!(selected(&repo, &options)?["state"], "top_gap");

    set_mtime(&repo.join(TEST_FILE), 30)?;
    set_mtime(&ledger, 40)?;
    let stale = selected(&repo, &options)?;
    assert_eq!(stale["state"], "stale_artifact", "{stale}");
    let next = stale["next_command"].as_str().unwrap_or_default();
    let (exposure_step, ledger_step) = next.split_once(" && ").unwrap_or((next, ""));
    assert!(exposure_step.starts_with("ripr check --root "), "{stale}");
    assert!(exposure_step.ends_with("repo-exposure.json"), "{stale}");
    assert!(
        ledger_step.starts_with("ripr reports gap-ledger "),
        "{stale}"
    );

    set_mtime(&exposure, 40)?;
    assert_eq!(selected(&repo, &options)?["state"], "top_gap");
    cleanup(&repo)
}

/// Review of #21895: a ledger the caller supplied and `ripr` did not build
/// from a repo-exposure report got a command that writes over it.
#[test]
fn a_supplied_rust_ledger_is_stale_without_a_command_that_overwrites_it() -> Result<(), String> {
    let repo = repo_with_sources("first-pr-rust-stale-supplied-ledger")?;
    let ledger = repo.join("team/ledger.json");
    write_json(&ledger, ledger_with_repairable_gap())?;
    set_mtime(&ledger, 20)?;
    let options = FirstPrOptions {
        gap_ledger: "team/ledger.json".to_string(),
        gap_ledger_explicit: true,
        ..FirstPrOptions::default()
    };
    assert_eq!(selected(&repo, &options)?["state"], "top_gap");

    set_mtime(&repo.join(TEST_FILE), 30)?;
    let stale = selected(&repo, &options)?;
    assert_eq!(stale["state"], "stale_artifact", "{stale}");
    let message = stale["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("supplied gap decision ledger `team/ledger.json` predates"),
        "{stale}"
    );
    assert!(stale["next_command"].is_null(), "{stale}");
    assert!(stale.get("repair_command").is_none(), "{stale}");
    cleanup(&repo)
}

/// #22826: a named file the ledger read and that is gone now makes the repair
/// stale; a named file the ledger never read may still have to be written.
#[test]
fn a_ledger_is_stale_when_a_file_it_read_is_gone() -> Result<(), String> {
    let repo = repo_with_sources("first-pr-rust-removed-source")?;
    let exposure = repo.join(DEFAULT_REPO_EXPOSURE);
    write_json(&exposure, json!({}))?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    let mut contents = ledger_with_repairable_gap();
    contents["inputs"] = json!({"source_kind": "repo_exposure", "records": DEFAULT_REPO_EXPOSURE});
    let recorded = |file: &str| json!({"path": file, "digest": "sha256:00"});
    let options = FirstPrOptions::default();

    for removed in ["src/pricing.rs", TEST_FILE] {
        let path = repo.join(removed);
        let kept = fs::read(&path).map_err(|err| format!("read {removed}: {err}"))?;
        contents["source_subject"] = json!({"digest_algorithm": "sha256", "files": [
            recorded("src/pricing.rs"),
            recorded(TEST_FILE),
        ]});
        write_json(&ledger, contents.clone())?;
        assert_eq!(selected(&repo, &options)?["state"], "top_gap", "{removed}");

        fs::remove_file(&path).map_err(|err| format!("remove {removed}: {err}"))?;
        let stale = selected(&repo, &options)?;
        assert_eq!(stale["state"], "stale_artifact", "{stale}");
        let message = stale["message"].as_str().unwrap_or_default();
        assert!(
            message.contains(&format!("predates the removal of `{removed}`")),
            "{stale}"
        );
        let next = stale["next_command"].as_str().unwrap_or_default();
        assert!(next.starts_with("ripr check --root "), "{stale}");
        assert!(stale.get("repair_command").is_none(), "{stale}");
        check_blocked_packet_is_current(&repo, &options)?;

        // Without a recorded digest nothing says that the file ever existed.
        for file in [json!({"path": removed, "digest": null}), json!({})] {
            contents["source_subject"]["files"] = json!([file]);
            write_json(&ledger, contents.clone())?;
            assert_eq!(selected(&repo, &options)?["state"], "top_gap", "{removed}");
        }
        fs::write(&path, &kept).map_err(|err| format!("restore {removed}: {err}"))?;
        set_mtime(&path, 10)?;
    }
    cleanup(&repo)
}

/// #22826: a Rust pull request usually takes its repair from the review
/// cards. They record no files, so the gap ledger beside them decides.
#[test]
fn review_cards_are_stale_when_a_file_the_ledger_read_is_gone() -> Result<(), String> {
    let repo = repo_with_sources("first-pr-rust-removed-card-source")?;
    write_no_top_gap_ledger(&repo)?;
    let ledger = repo.join(DEFAULT_GAP_LEDGER);
    let mut contents = read_packet(&ledger)?;
    write_json(
        &repo.join(DEFAULT_REVIEW_COMMENTS),
        review_comments_report(vec![review_card("seam-b", Some(CARD_REPAIR_COMMAND))]),
    )?;
    let options = FirstPrOptions::default();
    let test = repo.join(TEST_FILE);
    fs::remove_file(&test).map_err(|err| format!("remove test: {err}"))?;
    assert_eq!(selected(&repo, &options)?["state"], "top_gap");

    contents["source_subject"] = json!({"digest_algorithm": "sha256", "files": [
        {"path": TEST_FILE, "digest": "sha256:00"},
    ]});
    write_json(&ledger, contents)?;
    let stale = selected(&repo, &options)?;
    assert_eq!(stale["state"], "stale_artifact", "{stale}");
    let message = stale["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("predate the removal of `tests/pricing.rs`"),
        "{stale}"
    );
    let next = stale["next_command"].as_str().unwrap_or_default();
    assert!(next.starts_with("ripr review-comments --root "), "{stale}");
    assert!(stale.get("repair_command").is_none(), "{stale}");
    cleanup(&repo)
}
