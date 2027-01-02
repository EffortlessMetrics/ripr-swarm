#![cfg(not(ripr_lib_test_skip = "edit_cage"))]
#[test]
fn operation_markers_decide_the_path_commit_operation() {
    // #16440: Git's own order. A merge blocks first, then a pick (a
    // rebase pick only under `rebase-merge` with an equal `REBASE_HEAD`),
    // then a revert; a plain rebase stop allows a path commit; any other
    // answer shape is an error the callers treat as unverified.
    let answer = ".git/rebase-merge\n.git/rebase-apply\n.git/MERGE_HEAD\n.git/CHERRY_PICK_HEAD\n.git/REVERT_HEAD\n.git/REBASE_HEAD\n.git/reftable";
    let heads = |cherry: &'static str, rebase: &'static str| {
        move |path: &str| -> Result<String, String> {
            if path.ends_with("CHERRY_PICK_HEAD") {
                Ok(format!("{cherry}\n"))
            } else if path.ends_with("REBASE_HEAD") {
                Ok(rebase.to_string())
            } else {
                Err(format!("unexpected read of {path}"))
            }
        }
    };
    let decide = |present: &'static [&'static str], cherry, rebase| {
        operation_from_markers(
            answer,
            move |path| Ok(present.iter().any(|marker| path.ends_with(marker))),
            heads(cherry, rebase),
        )
    };
    let with = |present| decide(present, "c1", "r1");
    assert_eq!(with(&[]), Ok(None));
    assert_eq!(with(&["MERGE_HEAD"]), Ok(Some(PathCommitOperation::Merge)));
    assert_eq!(
        with(&["CHERRY_PICK_HEAD"]),
        Ok(Some(PathCommitOperation::CherryPick))
    );
    assert_eq!(
        with(&["REVERT_HEAD"]),
        Ok(Some(PathCommitOperation::Revert))
    );
    // A rebase stop with no merge or pick marker keeps the commit.
    assert_eq!(with(&["rebase-merge", "REBASE_HEAD"]), Ok(None));
    assert_eq!(with(&["rebase-apply"]), Ok(None));
    // A merge beside a rebase state (`git rebase -r` stopped on a
    // conflicted merge) blocks first, as Git checks it first.
    assert_eq!(
        with(&[
            "rebase-merge",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REBASE_HEAD"
        ]),
        Ok(Some(PathCommitOperation::Merge))
    );
    assert_eq!(
        with(&["rebase-apply", "MERGE_HEAD"]),
        Ok(Some(PathCommitOperation::Merge))
    );
    // A revert begun at a rebase stop still blocks.
    assert_eq!(
        with(&["rebase-merge", "REVERT_HEAD", "REBASE_HEAD"]),
        Ok(Some(PathCommitOperation::Revert))
    );
    // `CHERRY_PICK_HEAD` beside a rebase state: Git refuses the path
    // commit, naming a rebase only under `rebase-merge` with an equal
    // `REBASE_HEAD`, and a cherry-pick otherwise. The heads are compared
    // without their newline.
    let rebase_pick = &["rebase-merge", "CHERRY_PICK_HEAD", "REBASE_HEAD"];
    assert_eq!(
        decide(rebase_pick, "abc", "abc\n"),
        Ok(Some(PathCommitOperation::RebasePick))
    );
    assert_eq!(
        decide(rebase_pick, "abc", "def\n"),
        Ok(Some(PathCommitOperation::CherryPick))
    );
    assert_eq!(
        decide(
            &["rebase-apply", "CHERRY_PICK_HEAD", "REBASE_HEAD"],
            "abc",
            "abc"
        ),
        Ok(Some(PathCommitOperation::CherryPick))
    );
    // A `break` or `exec` stop leaves no `REBASE_HEAD`: a pick there is a
    // cherry-pick, read without the absent head.
    assert_eq!(
        operation_from_markers(
            answer,
            |path| Ok(path.ends_with("rebase-merge") || path.ends_with("CHERRY_PICK_HEAD")),
            |path| Err(format!("unexpected read of {path}")),
        ),
        Ok(Some(PathCommitOperation::CherryPick))
    );
    // A present head that cannot be read is an error, never "no
    // operation".
    assert_eq!(
        operation_from_markers(
            answer,
            |path| {
                Ok(path.ends_with("rebase-merge")
                    || path.ends_with("CHERRY_PICK_HEAD")
                    || path.ends_with("REBASE_HEAD"))
            },
            |path| if path.ends_with("REBASE_HEAD") {
                Err("read .git/REBASE_HEAD: permission denied".to_string())
            } else {
                Ok("abc".to_string())
            },
        ),
        Err("read .git/REBASE_HEAD: permission denied".to_string())
    );
    let unexpected = |answer: &str| {
        operation_from_markers(answer, |_| Ok(true), |_| Ok(String::new()))
            .map_err(|error| error.starts_with("unexpected git-path answer"))
    };
    assert_eq!(unexpected(".git/MERGE_HEAD"), Err(true));
    assert_eq!(unexpected(""), Err(true));
    // The five-row answer from before `REBASE_HEAD` was asked, and the
    // six-row one from before `reftable` was asked, are refused.
    assert_eq!(
        unexpected(
            ".git/rebase-merge\n.git/rebase-apply\n.git/MERGE_HEAD\n.git/CHERRY_PICK_HEAD\n.git/REVERT_HEAD"
        ),
        Err(true)
    );
    assert_eq!(
        unexpected(
            ".git/rebase-merge\n.git/rebase-apply\n.git/MERGE_HEAD\n.git/CHERRY_PICK_HEAD\n.git/REVERT_HEAD\n.git/REBASE_HEAD"
        ),
        Err(true)
    );
    // #16653: under the reftable backend the absence of the pick and
    // revert markers as files establishes nothing, so an answer with no
    // pick or revert file present is an error, before any head is read.
    // `MERGE_HEAD` stays a file there, so a merge is still named.
    assert_eq!(
        with(&["reftable"]).map_err(|error| error.contains("reftable")),
        Err(true)
    );
    assert_eq!(
        with(&["reftable", "rebase-merge"]).map_err(|error| error.contains("reftable")),
        Err(true)
    );
    assert_eq!(
        with(&["reftable", "MERGE_HEAD"]),
        Ok(Some(PathCommitOperation::Merge))
    );
    // A blank row inside the answer, and a presence test that cannot
    // answer, are errors too: neither establishes "no operation".
    let blank = ".git/rebase-merge\n.git/rebase-apply\n\n.git/CHERRY_PICK_HEAD\n.git/REVERT_HEAD\n.git/REBASE_HEAD\n.git/reftable";
    assert_eq!(
        operation_from_markers(blank, |_| Ok(false), |_| Ok(String::new()))
            .map_err(|error| error.starts_with("blank git-path row")),
        Err(true)
    );
    assert_eq!(
        operation_from_markers(
            answer,
            |path| if path.ends_with("MERGE_HEAD") {
                Err("permission denied".to_string())
            } else {
                Ok(false)
            },
            |_| Ok(String::new()),
        ),
        Err("permission denied".to_string())
    );
}
use super::*;
use crate::testing::fixture_git::fixture_git_ok as git_ok;
use serde::de::DeserializeOwned;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn persist_latency_trace_line_keeps_the_phase_spelling() {
    assert_eq!(
        persist_latency_trace_line("baseline_git_inventory", Duration::from_millis(7)),
        "ripr_persist_latency phase=baseline_git_inventory status=ok duration_ms=7"
    );
}

#[test]
fn capture_trace_labels_keep_baseline_and_reevaluate_distinct() {
    // #6917: the after-phase recapture must never aggregate as
    // baseline work. The CLI journey tests pin the emitted lines;
    // this pins the label contract itself.
    assert_eq!(CaptureTraceLabel::Baseline.as_str(), "baseline");
    assert_eq!(CaptureTraceLabel::Reevaluation.as_str(), "reevaluate");
}

#[test]
fn eol_normalized_digest_tracks_crlf_only() -> Result<(), String> {
    // An LF-only file: normalization would be the identity, so no
    // normalized digest is retained and the exact digest already proves
    // content identity.
    if let Some(digest) = eol_normalized_file_digest(b"pub fn price() {}\n") {
        return Err(format!(
            "an LF-only file recorded a normalized digest: {digest}"
        ));
    }
    // A CRLF file: the normalized digest is the digest of the LF bytes,
    // which is what a flip to LF (or from LF) must compare equal to.
    let normalized = eol_normalized_file_digest(b"pub fn price() {}\r\n")
        .ok_or_else(|| "a CRLF file must record a normalized digest".to_string())?;
    let lf_digest = format!("{:x}", Sha256::digest(b"pub fn price() {}\n"));
    if normalized != lf_digest {
        return Err("the normalized digest must equal the LF digest".to_string());
    }
    // A lone `\r` is content, not a line ending: it must not normalize
    // away, or an autocrlf comparison could mask a real byte change.
    if eol_normalized_file_digest(b"pub fn price() {}\r").is_some() {
        return Err("a lone carriage return must not normalize away".to_string());
    }
    Ok(())
}

/// #9823: N re-evaluations of one worktree under one policy inside a
/// scope capture it once, and every reading still sees the same delta.
/// Negative controls: an edit made after the scope ends is observed by
/// the next scope (the memo never outlives a status call), a differing
/// policy recaptures, and with no scope every evaluation captures.
#[test]
fn reevaluation_scope_shares_one_capture_without_hiding_later_edits() -> Result<(), String> {
    let fixture = git_fixture("reevaluation-memo")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    let edited = "fn boundary() {}\n\n#[test]\nfn focused() {}\n";
    let changed_paths = |baseline: &AttemptBaseline| -> Result<Vec<String>, String> {
        let (delta, _) = evaluate_repository_edit_cage_with_delta(baseline)?;
        Ok(delta
            .changes
            .iter()
            .map(|change| change.path.display().to_string())
            .collect())
    };
    {
        let scope = ReevaluationMemoScope::begin();
        let first = changed_paths(&baseline)?;
        let second = changed_paths(&baseline)?;
        let third = changed_paths(&baseline)?;
        if scope.captures() != 1 || first != second || second != third {
            return Err(format!(
                "three same-policy readings must share one capture: {} captures",
                scope.captures()
            ));
        }
        // A second baseline for the same root and policy shares it too.
        let other = capture_attempt_baseline(&fixture.root, &policy()?)?;
        changed_paths(&other)?;
        if scope.captures() != 1 {
            return Err("an equal-policy baseline must reuse the capture".to_string());
        }
        // A differing policy recaptures.
        let mut wider = policy()?;
        wider
            .allowed_edit_surface
            .push(CagePathRule::exact("tests/extra.rs")?);
        let differing = capture_attempt_baseline(&fixture.root, &wider)?;
        changed_paths(&differing)?;
        if scope.captures() != 2 {
            return Err("a differing policy must recapture".to_string());
        }
    }
    // The edit lands after the scope: the next scope observes it.
    fs::write(fixture.root.join("tests/pricing.rs"), edited)
        .map_err(|err| format!("write focused test edit: {err}"))?;
    {
        let scope = ReevaluationMemoScope::begin();
        let after_edit = changed_paths(&baseline)?;
        if scope.captures() != 1 || !after_edit.iter().any(|path| path == "tests/pricing.rs") {
            return Err(format!(
                "a new scope must observe the edit, saw {after_edit:?}"
            ));
        }
    }
    // Control: with no scope, every evaluation captures on its own.
    let outside = changed_paths(&baseline)?;
    if !outside.iter().any(|path| path == "tests/pricing.rs") {
        return Err("an unscoped evaluation must observe the edit".to_string());
    }
    Ok(())
}

/// #9823: a failed capture is never kept, so a scope cannot turn a
/// transient capture error into a cached answer.
#[test]
fn reevaluation_scope_does_not_cache_a_failed_capture() -> Result<(), String> {
    let fixture = git_fixture("reevaluation-memo-error")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    let scope = ReevaluationMemoScope::begin();
    fs::remove_dir_all(&fixture.root).map_err(|err| format!("remove fixture root: {err}"))?;
    if evaluate_repository_edit_cage_with_delta(&baseline).is_ok() {
        return Err("a capture without a worktree must fail".to_string());
    }
    if scope.captures() != 0 {
        return Err("a failed capture must not be counted or kept".to_string());
    }
    Ok(())
}

/// A `core.autocrlf` line-ending flip between the before and after
/// phases is git-invisible and names no author: the cage compares
/// CRLF-normalized digests for the changed-path decision, so flipping a
/// forbidden production file's endings LF->CRLF beside a real test edit
/// must not enter the delta or refuse the file (#7377), while a real
/// content change to the same file still does. The skip is only sound
/// because Git itself rewrites the path here (`core.autocrlf true`): the
/// fixture shares `autocrlf false`, so this test opts its repository in
/// before the baseline captures.
#[test]
fn eol_only_flip_of_a_forbidden_file_is_not_an_edit() -> Result<(), String> {
    let fixture = git_fixture("eol-flip")?;
    git_ok(&fixture.root, &["config", "core.autocrlf", "true"])?;
    let policy = policy()?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    // The focused test edit the attempt exists for.
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        "fn boundary() {}\n\n#[test]\nfn focused() {}\n",
    )
    .map_err(|err| format!("write focused test edit: {err}"))?;
    // The checkout-rewrite flip: only the production file's endings move.
    fs::write(fixture.root.join("src/pricing.rs"), "pub fn price() {}\r\n")
        .map_err(|err| format!("rewrite CRLF production file: {err}"))?;
    let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
    if delta
        .changes
        .iter()
        .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
    {
        return Err(format!(
            "the EOL flip entered the delta as an edit: {delta:?}"
        ));
    }
    if verdict.status != EditCageVerdictStatus::Compliant {
        return Err(format!(
            "the EOL flip moved the verdict beside a real test edit: {verdict:?}"
        ));
    }
    // #13833: the skip is reported beside the verdict, naming exactly the
    // flipped file and not the real test edit.
    let (_, _, _, line_ending_only) = evaluate_repository_edit_cage_with_captured_digest(
        &baseline,
        HeadMovement::RequireBaselineHead,
        None,
    )?;
    if line_ending_only != vec!["src/pricing.rs".to_string()] {
        return Err(format!(
            "the EOL flip must be reported as line-ending-only: {line_ending_only:?}"
        ));
    }
    // Control: a real content change to the same file still enters the
    // delta and still refuses as a forbidden path.
    fs::write(
        fixture.root.join("src/pricing.rs"),
        "pub fn price() { /* real change */ }\r\n",
    )
    .map_err(|err| format!("rewrite production file with a real change: {err}"))?;
    let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
    if !delta
        .changes
        .iter()
        .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
    {
        return Err("a real edit to the flipped file must enter the delta".to_string());
    }
    let (_, _, _, line_ending_only) = evaluate_repository_edit_cage_with_captured_digest(
        &baseline,
        HeadMovement::RequireBaselineHead,
        None,
    )?;
    if !line_ending_only.is_empty() {
        return Err(format!(
            "a real edit must not be reported as line-ending-only: {line_ending_only:?}"
        ));
    }
    if verdict.status != EditCageVerdictStatus::Violated
        || !verdict
            .violations
            .iter()
            .any(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
    {
        return Err(format!(
            "a real edit must still refuse as a forbidden path: {verdict:?}"
        ));
    }
    Ok(())
}

/// Control for the EOL skip gate: when Git would NOT normalize the path
/// (`core.autocrlf false` and no `text` attribute, the shared fixture's
/// spelling), a deliberate LF->CRLF flip of a forbidden file stays
/// visible to `git status` and must keep naming an author: it enters the
/// delta and refuses as a forbidden path instead of being silently
/// skipped (#7377 review).
#[test]
fn eol_flip_without_git_normalization_remains_an_edit() -> Result<(), String> {
    let fixture = git_fixture("eol-flip-visible")?;
    let policy = policy()?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    fs::write(fixture.root.join("src/pricing.rs"), "pub fn price() {}\r\n")
        .map_err(|err| format!("rewrite CRLF production file: {err}"))?;
    let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
    if !delta
        .changes
        .iter()
        .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
    {
        return Err(format!("a git-visible EOL flip left the delta: {delta:?}"));
    }
    let (_, _, _, line_ending_only) = evaluate_repository_edit_cage_with_captured_digest(
        &baseline,
        HeadMovement::RequireBaselineHead,
        None,
    )?;
    if !line_ending_only.is_empty() {
        return Err(format!(
            "a git-visible EOL flip must not be reported as skipped: {line_ending_only:?}"
        ));
    }
    if verdict.status != EditCageVerdictStatus::Violated
        || !verdict
            .violations
            .iter()
            .any(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
    {
        return Err(format!(
            "a git-visible EOL flip must refuse as a forbidden path: {verdict:?}"
        ));
    }
    Ok(())
}

/// `text=auto` opts a file into normalization even when
/// `core.autocrlf` is false (#7377 review): the attribute alone makes
/// an LF->CRLF flip of a text file git-invisible, so the skip must
/// fire and the verdict stays Compliant beside the real test edit.
#[test]
fn eol_flip_with_text_auto_is_skipped_even_when_autocrlf_false() -> Result<(), String> {
    let fixture = git_fixture("eol-flip-text-auto")?;
    fs::write(fixture.root.join(".gitattributes"), "*.rs text=auto\n")
        .map_err(|err| format!("write attributes: {err}"))?;
    git_ok(&fixture.root, &["add", ".gitattributes"])?;
    git_ok(&fixture.root, &["commit", "-qm", "attributes"])?;
    let policy = policy()?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    // The focused test edit the attempt exists for.
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        "fn boundary() {}\n\n#[test]\nfn focused() {}\n",
    )
    .map_err(|err| format!("write focused test edit: {err}"))?;
    // The attribute-driven rewrite: only the production file's endings move.
    fs::write(fixture.root.join("src/pricing.rs"), "pub fn price() {}\r\n")
        .map_err(|err| format!("rewrite CRLF production file: {err}"))?;
    let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
    if delta
        .changes
        .iter()
        .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
    {
        return Err(format!(
            "the text=auto EOL flip entered the delta as an edit: {delta:?}"
        ));
    }
    if verdict.status != EditCageVerdictStatus::Compliant {
        return Err(format!(
            "the text=auto EOL flip moved the verdict beside a real test edit: {verdict:?}"
        ));
    }
    Ok(())
}

/// Git never rewrites content it sniffs as binary (a NUL in the first
/// 8000 bytes), under `text=auto` and `core.autocrlf` alike (#7377
/// review): a CRLF-only change in such a forbidden file stays
/// git-visible, so the skip must NOT fire and the cage must refuse it
/// as a forbidden path.
#[test]
fn eol_flip_of_git_binary_content_remains_an_edit() -> Result<(), String> {
    let fixture = git_fixture("eol-flip-binary")?;
    git_ok(&fixture.root, &["config", "core.autocrlf", "true"])?;
    // Seed the worktree with binary content while the index still
    // holds the fixture's LF blob, so the flip below is CRLF-only.
    fs::write(
        fixture.root.join("src/pricing.rs"),
        b"pub fn price() {}\n\x00\n",
    )
    .map_err(|err| format!("seed binary production file: {err}"))?;
    let policy = policy()?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    fs::write(
        fixture.root.join("src/pricing.rs"),
        b"pub fn price() {}\r\n\x00\r\n",
    )
    .map_err(|err| format!("rewrite CRLF binary production file: {err}"))?;
    let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
    if !delta
        .changes
        .iter()
        .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
    {
        return Err(format!(
            "a git-visible binary EOL flip left the delta: {delta:?}"
        ));
    }
    if verdict.status != EditCageVerdictStatus::Violated
        || !verdict
            .violations
            .iter()
            .any(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
    {
        return Err(format!(
            "a git-visible binary EOL flip must refuse as a forbidden path: {verdict:?}"
        ));
    }
    Ok(())
}

/// A forced `text` attribute rewrites line endings regardless of
/// content — Git's binary sniff only gates automatic detection
/// (`text=auto`, `core.autocrlf`), not an explicit attribute (#7537
/// review). With the index already holding the NUL-bearing blob, a
/// CRLF-only flip of such a file stays git-invisible: the skip must
/// fire even though the content contains NUL.
#[test]
fn eol_flip_with_forced_text_is_skipped_even_for_binary_content() -> Result<(), String> {
    let fixture = git_fixture("eol-flip-forced-text")?;
    fs::write(fixture.root.join(".gitattributes"), "src/pricing.rs text\n")
        .map_err(|err| format!("write attributes: {err}"))?;
    git_ok(&fixture.root, &["add", ".gitattributes"])?;
    git_ok(&fixture.root, &["commit", "-qm", "attributes"])?;
    // Let the index hold the NUL-bearing blob so only CRLF moves.
    fs::write(
        fixture.root.join("src/pricing.rs"),
        b"pub fn price() {}\n\x00\n",
    )
    .map_err(|err| format!("seed binary production file: {err}"))?;
    git_ok(&fixture.root, &["add", "src/pricing.rs"])?;
    git_ok(&fixture.root, &["commit", "-qm", "seed binary"])?;
    let policy = policy()?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    // The focused test edit the attempt exists for.
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        "fn boundary() {}\n\n#[test]\nfn focused() {}\n",
    )
    .map_err(|err| format!("write focused test edit: {err}"))?;
    fs::write(
        fixture.root.join("src/pricing.rs"),
        b"pub fn price() {}\r\n\x00\r\n",
    )
    .map_err(|err| format!("rewrite CRLF binary production file: {err}"))?;
    let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
    if delta
        .changes
        .iter()
        .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
    {
        return Err(format!(
            "a forced-text EOL flip entered the delta as an edit: {delta:?}"
        ));
    }
    if verdict.status != EditCageVerdictStatus::Compliant {
        return Err(format!(
            "a forced-text EOL flip moved the verdict: {verdict:?}"
        ));
    }
    Ok(())
}

pub(super) struct GitFixture {
    pub(super) root: PathBuf,
}

struct ExternalFixture {
    root: PathBuf,
}

impl Drop for GitFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Drop for ExternalFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(super) fn git_fixture(name: &str) -> Result<GitFixture, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("clock before UNIX_EPOCH: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-edit-cage-{name}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(root.join("tests")).map_err(|err| format!("create fixture tests: {err}"))?;
    fs::create_dir_all(root.join("src")).map_err(|err| format!("create fixture src: {err}"))?;
    fs::write(root.join("tests/pricing.rs"), "fn boundary() {}\n")
        .map_err(|err| format!("write selected test: {err}"))?;
    fs::write(root.join("src/pricing.rs"), "pub fn price() {}\n")
        .map_err(|err| format!("write production file: {err}"))?;
    fs::write(root.join("Cargo.toml"), "[workspace]\n")
        .map_err(|err| format!("write config: {err}"))?;
    git_ok(&root, &["-c", "init.templateDir=", "init", "-q"])?;
    git_ok(&root, &["config", "user.email", "ripr@example.invalid"])?;
    git_ok(&root, &["config", "user.name", "RIPR Test"])?;
    git_ok(&root, &["config", "commit.gpgSign", "false"])?;
    git_ok(&root, &["config", "core.fileMode", "true"])?;
    git_ok(&root, &["config", "core.autocrlf", "false"])?;
    git_ok(&root, &["config", "core.symlinks", "true"])?;
    git_ok(&root, &["config", "core.hooksPath", ".no-hooks"])?;
    git_ok(&root, &["add", "."])?;
    git_ok(&root, &["commit", "-qm", "baseline"])?;
    Ok(GitFixture { root })
}

fn external_fixture(name: &str) -> Result<ExternalFixture, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("clock before UNIX_EPOCH: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-edit-cage-external-{name}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&root)
        .map_err(|err| format!("create external fixture {}: {err}", root.display()))?;
    Ok(ExternalFixture { root })
}

fn policy() -> Result<EditCagePolicy, String> {
    Ok(EditCagePolicy {
        selected_target: CagePathRule::exact("tests/pricing.rs")?,
        allowed_edit_surface: vec![CagePathRule::exact("tests/pricing.rs")?],
        forbidden_paths: vec![
            CagePathRule::subtree("src")?,
            CagePathRule::exact("Cargo.toml")?,
        ],
        expected_operational_writes: vec![CagePathRule::subtree("target/ripr")?],
        ignored_build_output: None,
        untracked_build_lockfile: None,
        inline_test_module_target: false,
        external_test_file_target: true,
        declared_cargo_test_target: false,
        new_test_proposal: None,
    })
}

const SELECTED_TEST_COMPLIANT_EDIT: &str = "fn boundary() {}\n\n#[test]\nfn added() {}\n";

fn admitted_external_test_observation() -> external_test_file_region::ExternalTestFileObservation {
    external_test_file_region::ExternalTestFileObservation {
        path: "tests/pricing.rs".to_string(),
        admitted: true,
        reason: None,
    }
}

fn delta_with_admitted_external_test(changes: Vec<AttemptPathChange>) -> AttemptDelta {
    AttemptDelta {
        comparable: true,
        inline_test_region: None,
        external_test_file_region: Some(admitted_external_test_observation()),
        changes,
    }
}

fn integration_proposal_policy() -> Result<EditCagePolicy, String> {
    let mut policy = policy()?;
    policy.selected_target = CagePathRule::exact("tests/price.rs")?;
    policy.allowed_edit_surface = vec![CagePathRule::exact("tests/price.rs")?];
    policy.new_test_proposal = Some(FollowedNewTestProposal {
        kind: crate::analysis::new_test_target::NewTestKind::Integration,
        file: "tests/price.rs".to_string(),
    });
    Ok(policy)
}

/// #13203: a created file at the proposed path is credited; a file at any
/// other path, even another test surface, is not.
#[test]
fn integration_proposal_is_bound_only_by_the_created_proposed_file() -> Result<(), String> {
    let fixture = git_fixture("proposal-bound")?;
    let policy = integration_proposal_policy()?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    fs::write(fixture.root.join("tests/price.rs"), "#[test]\nfn t() {}\n")
        .map_err(|err| format!("create proposed file: {err}"))?;
    let (_, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
    if verdict.status != EditCageVerdictStatus::Compliant {
        return Err(format!("the proposed file was not credited: {verdict:?}"));
    }

    let fixture = git_fixture("proposal-other-file")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    fs::write(
        fixture.root.join("tests/elsewhere.rs"),
        "#[test]\nfn t() {}\n",
    )
    .map_err(|err| format!("create out-of-cage file: {err}"))?;
    let (_, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
    let kinds: Vec<_> = verdict.violations.iter().map(|v| v.kind).collect();
    if verdict.status != EditCageVerdictStatus::Violated
        || !kinds.contains(&EditCageViolationKind::OutsideAllowedSurface)
        || !kinds.contains(&EditCageViolationKind::SelectedTargetNotChanged)
    {
        return Err(format!("an out-of-cage file was credited: {verdict:?}"));
    }
    Ok(())
}

/// #13203: an integration proposal whose file already exists is stale at
/// the moment it is bound, and an existing file later seen as modified is
/// stale at the verdict.
#[test]
fn integration_proposal_for_an_existing_file_is_stale() -> Result<(), String> {
    let fixture = git_fixture("proposal-stale")?;
    fs::write(fixture.root.join("tests/price.rs"), "fn existing() {}\n")
        .map_err(|err| format!("pre-create proposed file: {err}"))?;
    git_ok(&fixture.root, &["add", "."])?;
    git_ok(&fixture.root, &["commit", "-qm", "file appeared"])?;
    let policy = integration_proposal_policy()?;
    match capture_attempt_baseline(&fixture.root, &policy) {
        Err(error) if error.contains("proposal is stale") => {}
        other => {
            return Err(format!(
                "a stale proposal was bound: {:?}",
                other.map(|_| ())
            ));
        }
    }
    let delta = AttemptDelta {
        comparable: true,
        changes: vec![AttemptPathChange::modified("tests/price.rs")],
        inline_test_region: None,
        external_test_file_region: None,
    };
    let verdict = evaluate_edit_cage(&policy, &delta);
    if verdict.status != EditCageVerdictStatus::Violated
        || !verdict
            .violations
            .iter()
            .any(|v| v.kind == EditCageViolationKind::StaleNewTestProposal)
    {
        return Err(format!(
            "a modified proposed file was credited: {verdict:?}"
        ));
    }
    Ok(())
}

fn inline_proposal_policy(file: &str, confined: bool) -> Result<EditCagePolicy, String> {
    let mut policy = policy()?;
    policy.selected_target = CagePathRule::exact(file)?;
    policy.allowed_edit_surface = vec![CagePathRule::exact(file)?];
    policy.forbidden_paths = vec![CagePathRule::exact("Cargo.toml")?];
    policy.inline_test_module_target = confined;
    policy.external_test_file_target = false;
    policy.new_test_proposal = Some(FollowedNewTestProposal {
        kind: crate::analysis::new_test_target::NewTestKind::InlineUnit,
        file: file.to_string(),
    });
    Ok(policy)
}

/// #13203: an inline proposal names an existing production file. Missing
/// at bind time is refused (by the region capture when the module is
/// confined, by the proposal's own check otherwise), and a created inline
/// target is stale at the verdict.
#[test]
fn inline_proposal_for_a_missing_file_is_stale() -> Result<(), String> {
    let fixture = git_fixture("inline-proposal-missing")?;
    let confined = inline_proposal_policy("src/absent.rs", true)?;
    if capture_attempt_baseline(&fixture.root, &confined).is_ok() {
        return Err("an inline proposal for a missing file was bound".to_string());
    }
    let unconfined = inline_proposal_policy("src/absent.rs", false)?;
    match capture_attempt_baseline(&fixture.root, &unconfined) {
        Err(error) if error.contains("proposal is stale") => {}
        other => {
            return Err(format!(
                "a stale inline proposal was bound: {:?}",
                other.map(|_| ())
            ));
        }
    }
    let policy = inline_proposal_policy("src/pricing.rs", true)?;
    let delta = AttemptDelta {
        comparable: true,
        changes: vec![AttemptPathChange::added("src/pricing.rs")],
        inline_test_region: None,
        external_test_file_region: None,
    };
    let verdict = evaluate_edit_cage(&policy, &delta);
    if verdict.status != EditCageVerdictStatus::Violated
        || !verdict
            .violations
            .iter()
            .any(|v| v.kind == EditCageViolationKind::StaleNewTestProposal)
    {
        return Err(format!("a created inline target was credited: {verdict:?}"));
    }
    Ok(())
}

/// #13203: a symlink at the integration path is something there, so the
/// proposal is stale at bind time and fails closed.
#[cfg(unix)]
#[test]
fn integration_proposal_over_a_symlink_is_stale() -> Result<(), String> {
    let fixture = git_fixture("proposal-symlink")?;
    std::os::unix::fs::symlink("pricing.rs", fixture.root.join("tests/price.rs"))
        .map_err(|err| format!("create symlink: {err}"))?;
    match capture_attempt_baseline(&fixture.root, &integration_proposal_policy()?) {
        Err(error) if error.contains("proposal is stale") => Ok(()),
        other => Err(format!(
            "a proposal over a symlink was bound: {:?}",
            other.map(|_| ())
        )),
    }
}

/// #13203: the followed proposal must agree with the cage's own shape; a
/// disagreement fails closed as an invalid policy, never a credited edit.
#[test]
fn proposal_kind_must_agree_with_the_cage_shape() -> Result<(), String> {
    let mut inline_without_confinement = integration_proposal_policy()?;
    if let Some(proposal) = inline_without_confinement.new_test_proposal.as_mut() {
        proposal.kind = crate::analysis::new_test_target::NewTestKind::InlineUnit;
    }
    let mut other_file = integration_proposal_policy()?;
    if let Some(proposal) = other_file.new_test_proposal.as_mut() {
        proposal.file = "tests/other.rs".to_string();
    }
    let delta = AttemptDelta {
        comparable: true,
        changes: vec![AttemptPathChange::added("tests/price.rs")],
        inline_test_region: None,
        external_test_file_region: None,
    };
    for policy in [inline_without_confinement, other_file] {
        let verdict = evaluate_edit_cage(&policy, &delta);
        if verdict.status != EditCageVerdictStatus::Incomparable {
            return Err(format!("a disagreeing proposal was credited: {verdict:?}"));
        }
    }
    Ok(())
}

#[test]
fn owned_backup_omission_requires_exact_new_untracked_identity() -> Result<(), String> {
    let fixture = git_fixture("owned-backup")?;
    let path = "target/ripr/workflow/after.json.ripr-preattempt-backup";
    let neighbor = "target/ripr/workflow/unrelated.json";
    fs::create_dir_all(fixture.root.join("target/ripr/workflow"))
        .map_err(|error| error.to_string())?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(fixture.root.join(path), b"prior").map_err(|error| error.to_string())?;
    fs::write(fixture.root.join(neighbor), b"neighbor").map_err(|error| error.to_string())?;
    let (delta, _) = evaluate_repository_edit_cage_with_head_movement(
        &baseline,
        HeadMovement::RequireBaselineHead,
    )?;
    let digest = format!("{:x}", Sha256::digest(b"prior"));
    let metadata = fs::metadata(fixture.root.join(path)).map_err(|error| error.to_string())?;
    let executable = is_executable(&metadata);
    let mut wrong = delta.clone();
    omit_owned_workflow_backups(
        &mut wrong,
        &baseline,
        &[(path.into(), "wrong".into(), executable)],
    )?;
    assert_eq!(wrong, delta, "a mismatched identity must stay in the delta");
    let mut exact = delta.clone();
    omit_owned_workflow_backups(&mut exact, &baseline, &[(path.into(), digest, executable)])?;
    assert!(
        !exact
            .changes
            .iter()
            .any(|change| change.path == Path::new(path))
    );
    assert!(
        exact
            .changes
            .iter()
            .any(|change| change.path == Path::new(neighbor))
    );

    // A baseline file cannot be reclassified as an invocation-owned new
    // backup, even if its new bytes happen to match the supplied digest.
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(fixture.root.join(path), b"changed").map_err(|error| error.to_string())?;
    let (mut changed, _) = evaluate_repository_edit_cage_with_head_movement(
        &baseline,
        HeadMovement::RequireBaselineHead,
    )?;
    let expected = changed.clone();
    omit_owned_workflow_backups(
        &mut changed,
        &baseline,
        &[(
            path.into(),
            format!("{:x}", Sha256::digest(b"changed")),
            executable,
        )],
    )?;
    assert_eq!(changed, expected);
    Ok(())
}

/// #8991: the predicate is bound to the real producer. An unparseable
/// after-source observed by `observe_attempt_inline_region` and refused by
/// `evaluate_edit_cage` is recognized, whether the broken text is in the
/// new test or in production code, and a production edit is not.
#[test]
fn unparseable_predicate_agrees_with_the_real_observation_and_cage() -> Result<(), String> {
    let baseline = inline_test_region::InlineTestRegionBaseline {
        path: "src/pricing.rs".to_string(),
        module_name: "tests".to_string(),
        package_identity: String::new(),
        source: "pub fn price() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n"
            .to_string(),
    };
    let mut policy = policy()?;
    policy.selected_target = CagePathRule::exact("src/pricing.rs")?;
    policy.allowed_edit_surface = vec![CagePathRule::exact("src/pricing.rs")?];
    policy.forbidden_paths = vec![CagePathRule::exact("Cargo.toml")?];
    policy.inline_test_module_target = true;
    policy.external_test_file_target = false;
    let verdict_for = |after: &str| {
        let observation = inline_test_region::observe_attempt_inline_region(
            inline_test_region::InlineTargetCopies {
                worktree: Ok(after.to_string()),
                index_matches: true,
                head_matches: true,
                object_unreadable: None,
                baseline: &baseline,
            },
        );
        evaluate_edit_cage(
            &policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: Some(observation),
                external_test_file_region: None,
                changes: vec![AttemptPathChange::modified("src/pricing.rs")],
            },
        )
    };
    // Broken text in a new test, and broken production code with no new
    // test: both read unparseable, both are recognized.
    for broken in [
        "pub fn price() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n    #[test]\n    fn b() { let = ; }\n}\n",
        "pub fn price( {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n",
    ] {
        let verdict = verdict_for(broken);
        assert_eq!(verdict.violations.len(), 1, "{verdict:?}");
        assert!(
            refusal_is_unparseable_selected_file(&verdict.violations[0]),
            "{verdict:?}"
        );
    }
    // Control: a parseable production edit is refused for another reason
    // and is not recognized.
    let verdict = verdict_for(
        "pub fn price() { let _ = 1; }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n",
    );
    assert_eq!(verdict.violations.len(), 1, "{verdict:?}");
    assert!(
        !refusal_is_unparseable_selected_file(&verdict.violations[0]),
        "{verdict:?}"
    );
    Ok(())
}

/// #16409: a path commit records the worktree copy, so it is unsafe for
/// a staged copy that differs from the worktree and from HEAD (the
/// staged work would be replaced, or an index-only change not
/// committed), and safe when the staged copy equals the worktree or
/// still equals HEAD.
#[test]
fn path_commit_is_unsafe_only_over_staged_work_the_worktree_lacks() {
    let (head, edit, staged) = (Some("h"), Some("w"), Some("s"));
    assert!(!path_commit_unsafe(head, edit, edit), "staged == worktree");
    assert!(!path_commit_unsafe(head, edit, head), "unstaged edit only");
    assert!(path_commit_unsafe(head, edit, staged), "staged apart (MM)");
    assert!(path_commit_unsafe(head, head, staged), "index-only change");
    assert!(path_commit_unsafe(head, edit, None), "staged deletion");
    assert!(
        !path_commit_unsafe(head, None, head),
        "worktree deletion only"
    );
    assert!(path_commit_unsafe(None, edit, None), "untracked file");
}

/// #16409 (checked with git): `git commit -- <new>` records an added
/// file whose index equals its worktree, fails for an untracked file,
/// and replaces an `AM` file's staged copy with its worktree copy.
#[test]
fn a_new_file_path_commit_hazard_names_what_git_does() {
    let copies = |worktree: Option<&str>, index: Option<&str>| PathCopies {
        committed: None,
        worktree: worktree.map(str::to_string),
        index: Ok(index.map(str::to_string)),
        entry: Ok(EntryFacts::default()),
    };
    assert_eq!(copies(Some("w"), Some("w")).commit_hazard(), None, "A");
    assert_eq!(
        copies(Some("w"), None).commit_hazard(),
        Some(PathCommitHazard::Untracked),
        "untracked"
    );
    assert_eq!(
        copies(Some("w"), Some("s")).commit_hazard(),
        Some(PathCommitHazard::StagedDiffers),
        "AM"
    );
    let unread = PathCopies {
        committed: Some("h".to_string()),
        worktree: Some("w".to_string()),
        index: Err(()),
        entry: Ok(EntryFacts::default()),
    };
    assert_eq!(unread.commit_hazard(), Some(PathCommitHazard::Unverified));
}

/// #16409 (checked with git 2.43): a path commit records the mode Git
/// derives for the worktree, so a staged `--chmod` over the same bytes is
/// lost; an intent-to-add entry stages nothing, so its commit is safe.
#[test]
fn a_path_commit_hazard_reads_entry_modes_and_intent_to_add() {
    let mode = |value: &str| Some(value.to_string());
    let copies = |committed: Option<&str>, index: Option<&str>, entry: EntryFacts| PathCopies {
        committed: committed.map(str::to_string),
        worktree: Some("w".to_string()),
        index: Ok(index.map(str::to_string)),
        entry: Ok(entry),
    };
    let staged_chmod = EntryFacts {
        committed_mode: mode("100644"),
        index_mode: mode("100755"),
        recorded_mode: mode("100644"),
        intent_to_add: false,
        status_silent: false,
        skip_worktree: false,
    };
    assert_eq!(
        copies(Some("h"), Some("w"), staged_chmod.clone()).commit_hazard(),
        Some(PathCommitHazard::StagedDiffers),
        "staged +x over the worktree's bytes"
    );
    let recorded = EntryFacts {
        recorded_mode: mode("100755"),
        ..staged_chmod
    };
    assert_eq!(
        copies(Some("h"), Some("w"), recorded).commit_hazard(),
        None,
        "the worktree carries the staged mode"
    );
    let worktree_chmod = EntryFacts {
        committed_mode: mode("100644"),
        index_mode: mode("100644"),
        recorded_mode: mode("100755"),
        intent_to_add: false,
        status_silent: false,
        skip_worktree: false,
    };
    assert_eq!(
        copies(Some("h"), Some("h"), worktree_chmod).commit_hazard(),
        None,
        "an unstaged chmod loses nothing staged"
    );
    let ita = EntryFacts {
        index_mode: mode("100644"),
        recorded_mode: mode("100644"),
        intent_to_add: true,
        ..EntryFacts::default()
    };
    assert_eq!(
        copies(None, Some("e69de"), ita.clone()).commit_hazard(),
        None,
        "intent-to-add"
    );
    assert_eq!(
        copies(
            None,
            Some("e69de"),
            EntryFacts {
                intent_to_add: false,
                ..ita
            }
        )
        .commit_hazard(),
        Some(PathCommitHazard::StagedDiffers),
        "a staged empty file since edited (AM)"
    );
    // Status silent while the worktree differs from the index: a
    // skip-worktree entry the path commit would not record.
    let hidden = EntryFacts {
        status_silent: true,
        ..EntryFacts::default()
    };
    assert_eq!(
        copies(Some("h"), Some("h"), hidden.clone()).commit_hazard(),
        Some(PathCommitHazard::Unverified),
        "skip-worktree edit"
    );
    let clean = PathCopies {
        worktree: Some("h".to_string()),
        ..copies(Some("h"), Some("h"), hidden)
    };
    assert_eq!(clean.commit_hazard(), None, "a clean path");
    // A staged change whose worktree copy matches the index: status
    // reports it, yet a skip-worktree flag makes the path commit skip it.
    let staged = EntryFacts {
        committed_mode: mode("100644"),
        index_mode: mode("100644"),
        recorded_mode: mode("100644"),
        ..EntryFacts::default()
    };
    assert_eq!(
        copies(Some("h"), Some("w"), staged.clone()).commit_hazard(),
        None,
        "control: a staged change the worktree carries commits"
    );
    assert_eq!(
        copies(
            Some("h"),
            Some("w"),
            EntryFacts {
                skip_worktree: true,
                ..staged
            }
        )
        .commit_hazard(),
        Some(PathCommitHazard::Unverified),
        "a skip-worktree staged change"
    );
    let unread_entry = PathCopies {
        entry: Err(()),
        ..copies(Some("h"), Some("w"), EntryFacts::default())
    };
    assert_eq!(
        unread_entry.commit_hazard(),
        Some(PathCommitHazard::Unverified)
    );
}

#[test]
fn inline_target_uncommitted_predicate_agrees_with_the_attempt_refusal() -> Result<(), String> {
    let fixture = git_fixture("inline-uncommitted-predicate")?;
    let committed_src =
        "pub fn price() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n";
    fs::write(fixture.root.join("src/pricing.rs"), committed_src)
        .map_err(|err| format!("write inline module: {err}"))?;
    git_ok(&fixture.root, &["add", "."])?;
    git_ok(&fixture.root, &["commit", "-qm", "inline module"])?;
    let mut policy = policy()?;
    policy.selected_target = CagePathRule::exact("src/pricing.rs")?;
    policy.allowed_edit_surface = vec![CagePathRule::exact("src/pricing.rs")?];
    policy.forbidden_paths = vec![CagePathRule::exact("Cargo.toml")?];
    policy.inline_test_module_target = true;
    policy.external_test_file_target = false;

    // Clean: the predicate and the attempt both admit.
    assert!(!inline_target_is_uncommitted(
        &fixture.root,
        "src/pricing.rs"
    ));
    capture_attempt_baseline(&fixture.root, &policy)?;

    // Worktree edit: both refuse, and the refusal is the uncommitted one.
    fs::write(
        fixture.root.join("src/pricing.rs"),
        committed_src.replace("price() {}", "price() { let _ = 1; }"),
    )
    .map_err(|err| format!("dirty worktree: {err}"))?;
    assert!(inline_target_is_uncommitted(
        &fixture.root,
        "src/pricing.rs"
    ));
    let refusal = capture_attempt_baseline(&fixture.root, &policy)
        .err()
        .ok_or("a dirty inline target must be refused")?;
    assert!(refusal.contains("uncommitted changes"), "{refusal}");

    // Staged-only edit (worktree restored to match the index): still dirty.
    git_ok(&fixture.root, &["add", "src/pricing.rs"])?;
    assert!(inline_target_is_uncommitted(
        &fixture.root,
        "src/pricing.rs"
    ));

    // A path HEAD does not carry is uncommitted; a repository with no
    // HEAD fails open to the attempt's own refusal.
    assert!(inline_target_is_uncommitted(&fixture.root, "src/new.rs"));
    // A committed symlink is not a comparable regular-file blob: defer.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("pricing.rs", fixture.root.join("src/link.rs"))
            .map_err(|err| format!("symlink: {err}"))?;
        git_ok(&fixture.root, &["add", "src/link.rs"])?;
        git_ok(&fixture.root, &["commit", "-qm", "symlink"])?;
        assert!(!inline_target_is_uncommitted(&fixture.root, "src/link.rs"));
    }
    // A subdirectory of the top-level is not an attempt root: defer to the
    // attempt (false) rather than resolving HEAD paths from the wrong base.
    fs::create_dir_all(fixture.root.join("sub"))
        .map_err(|err| format!("create subdirectory: {err}"))?;
    assert!(!inline_target_is_uncommitted(
        &fixture.root.join("sub"),
        "src/pricing.rs"
    ));
    // A git failure is not an answer: a corrupt index defers to the attempt.
    let index_path = fixture.root.join(".git/index");
    let saved = fs::read(&index_path).map_err(|err| format!("read index: {err}"))?;
    fs::write(&index_path, b"corrupt").map_err(|err| format!("corrupt index: {err}"))?;
    assert!(!inline_target_is_uncommitted(
        &fixture.root,
        "src/pricing.rs"
    ));
    fs::write(&index_path, saved).map_err(|err| format!("restore index: {err}"))?;
    // A tracked file deleted from the worktree differs from HEAD too.
    git_ok(&fixture.root, &["reset", "-q", "--hard"])?;
    assert!(!inline_target_is_uncommitted(
        &fixture.root,
        "src/pricing.rs"
    ));
    fs::remove_file(fixture.root.join("src/pricing.rs"))
        .map_err(|err| format!("delete target: {err}"))?;
    assert!(inline_target_is_uncommitted(
        &fixture.root,
        "src/pricing.rs"
    ));
    let unborn = external_fixture("inline-uncommitted-unborn")?;
    git_ok(&unborn.root, &["-c", "init.templateDir=", "init", "-q"])?;
    assert!(!inline_target_is_uncommitted(
        &unborn.root,
        "src/pricing.rs"
    ));
    Ok(())
}

/// #15265: the external test predicate shares the inline one for a file
/// HEAD carries, but leaves a file HEAD lacks to the attempt, which may
/// create a new external test file there.
#[test]
fn external_test_uncommitted_predicate_leaves_new_files_to_the_attempt() -> Result<(), String> {
    let fixture = git_fixture("external-test-uncommitted-predicate")?;
    fs::create_dir_all(fixture.root.join("tests"))
        .map_err(|err| format!("create tests dir: {err}"))?;
    let committed = "#[test]\nfn a() {}\n";
    fs::write(fixture.root.join("tests/pricing.rs"), committed)
        .map_err(|err| format!("write external test: {err}"))?;
    git_ok(&fixture.root, &["add", "."])?;
    git_ok(&fixture.root, &["commit", "-qm", "external test"])?;

    assert!(!external_test_target_is_uncommitted(
        &fixture.root,
        "tests/pricing.rs"
    ));
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        format!("{committed}\n#[test]\nfn b() {{}}\n"),
    )
    .map_err(|err| format!("dirty external test: {err}"))?;
    assert!(external_test_target_is_uncommitted(
        &fixture.root,
        "tests/pricing.rs"
    ));
    // Absent from HEAD: the inline predicate refuses, the external one defers.
    assert!(inline_target_is_uncommitted(&fixture.root, "tests/new.rs"));
    assert!(!external_test_target_is_uncommitted(
        &fixture.root,
        "tests/new.rs"
    ));
    Ok(())
}

fn commit_target_ignore(fixture: &GitFixture) -> Result<(), String> {
    fs::write(fixture.root.join(".gitignore"), "target/\n")
        .map_err(|err| format!("write target ignore: {err}"))?;
    git_ok(&fixture.root, &["add", ".gitignore"])?;
    git_ok(&fixture.root, &["commit", "-qm", "ignore target"])
}

fn create_oversized_ignored_file(fixture: &GitFixture, relative: &str) -> Result<(), String> {
    let path = fixture.root.join(relative);
    let parent = path
        .parent()
        .ok_or_else(|| format!("ignored fixture path has no parent: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("create ignored fixture parent {}: {err}", parent.display()))?;
    let file = fs::File::create(&path)
        .map_err(|err| format!("create ignored fixture {}: {err}", path.display()))?;
    file.set_len(MAX_CAPTURE_FILE_BYTES + 1)
        .map_err(|err| format!("size ignored fixture {}: {err}", path.display()))
}

fn mutate_oversized_file(fixture: &GitFixture, relative: &str) -> Result<(), String> {
    use std::io::Write as _;

    let path = fixture.root.join(relative);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .map_err(|err| format!("open ignored fixture {}: {err}", path.display()))?;
    // Stay between the bounded probe offsets so this helper can challenge
    // any accidental claim that sparse samples establish content identity.
    file.seek(SeekFrom::Start(1024 * 1024))
        .map_err(|err| format!("seek ignored fixture {}: {err}", path.display()))?;
    file.write_all(b"attempt-created movement")
        .map_err(|err| format!("mutate ignored fixture {}: {err}", path.display()))
}

fn require_invalid_json<T: DeserializeOwned>(raw: &str) -> Result<(), String> {
    match serde_json::from_str::<T>(raw) {
        Ok(_) => Err(format!("expected invalid JSON input to be rejected: {raw}")),
        Err(_) => Ok(()),
    }
}

#[test]
fn repository_delta_attributes_only_movement_after_the_exact_baseline() -> Result<(), String> {
    for staged in [false, true] {
        let fixture = git_fixture(if staged { "staged" } else { "unstaged" })?;
        fs::write(
            fixture.root.join("src/pricing.rs"),
            "pub fn price() { /* pre-existing user edit */ }\n",
        )
        .map_err(|err| format!("write pre-existing dirty source: {err}"))?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            "fn boundary() { /* pre-existing selected-test edit */ }\n",
        )
        .map_err(|err| format!("write pre-existing dirty selected test: {err}"))?;
        git_ok(&fixture.root, &["add", "tests/pricing.rs"])?;
        git_ok(&fixture.root, &["commit", "-qm", "pre-existing test edit"])?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            "fn boundary() { /* pre-existing selected-test edit */ }\n\n#[test]\nfn focused() {}\n",
        )
        .map_err(|err| format!("write selected test edit: {err}"))?;
        if staged {
            git_ok(&fixture.root, &["add", "tests/pricing.rs"])?;
        }

        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
        assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
    }
    Ok(())
}

#[test]
fn repository_delta_allows_expected_ignored_output_but_not_as_target_movement() -> Result<(), String>
{
    let fixture = git_fixture("ignored-output")?;
    fs::write(fixture.root.join(".gitignore"), "target/\n")
        .map_err(|err| format!("write gitignore: {err}"))?;
    git_ok(&fixture.root, &["add", ".gitignore"])?;
    git_ok(&fixture.root, &["commit", "-qm", "ignore target"])?;
    fs::create_dir_all(fixture.root.join("target/ripr/reports"))
        .map_err(|err| format!("create ignored reports: {err}"))?;
    fs::write(
        fixture.root.join("target/ripr/reports/agent-receipt.json"),
        "before\n",
    )
    .map_err(|err| format!("write baseline ignored output: {err}"))?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    fs::write(
        fixture.root.join("target/ripr/reports/agent-receipt.json"),
        "after\n",
    )
    .map_err(|err| format!("write changed ignored output: {err}"))?;

    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
    assert_eq!(
        verdict.changed_paths,
        vec![
            "target/ripr/reports/agent-receipt.json".to_string(),
            "tests/pricing.rs".to_string()
        ]
    );
    Ok(())
}

#[test]
fn unchanged_oversized_ignored_cache_does_not_poison_selected_test_edit() -> Result<(), String> {
    let fixture = git_fixture("ignored-oversized-unchanged")?;
    commit_target_ignore(&fixture)?;
    create_oversized_ignored_file(&fixture, "target/cache/preexisting.bin")?;

    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;

    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
    assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
    Ok(())
}

#[test]
fn oversized_ignored_cache_does_not_hide_source_or_config_edits() -> Result<(), String> {
    let fixture = git_fixture("ignored-oversized-forbidden")?;
    commit_target_ignore(&fixture)?;
    create_oversized_ignored_file(&fixture, "target/cache/preexisting.bin")?;

    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    fs::write(fixture.root.join("src/pricing.rs"), "pub fn changed() {}\n")
        .map_err(|err| format!("write forbidden source: {err}"))?;
    fs::write(fixture.root.join("Cargo.toml"), "[workspace]\nmembers=[]\n")
        .map_err(|err| format!("write forbidden config: {err}"))?;

    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
    assert_eq!(
        verdict.changed_paths,
        vec![
            "Cargo.toml".to_string(),
            "src/pricing.rs".to_string(),
            "tests/pricing.rs".to_string()
        ]
    );
    assert_eq!(
        verdict
            .violations
            .iter()
            .filter(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
            .count(),
        2
    );
    Ok(())
}

#[test]
fn changed_oversized_unknown_ignored_output_fails_closed() -> Result<(), String> {
    let fixture = git_fixture("ignored-oversized-unknown-change")?;
    commit_target_ignore(&fixture)?;
    create_oversized_ignored_file(&fixture, "target/cache/unknown.bin")?;

    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;

    #[cfg(windows)]
    {
        let path = fixture.root.join("target/cache/unknown.bin");
        let before_metadata =
            fs::metadata(&path).map_err(|err| format!("read ignored fixture timestamp: {err}"))?;
        let before_modified = before_metadata
            .modified()
            .map_err(|err| format!("read ignored fixture timestamp: {err}"))?;
        let mut before_work = MAX_CAPTURE_TOTAL_WORK_BYTES;
        let before_probe =
            bounded_ignored_file_identity(&path, &before_metadata, &mut before_work)?;
        let before_full = Sha256::digest(
            fs::read(&path).map_err(|err| format!("read ignored fixture before: {err}"))?,
        );
        let write = fs::OpenOptions::new().write(true).open(&path);
        let writable = "unknown ignored file remained writable during attempt";
        let error = write.err().ok_or_else(|| writable.to_string())?;
        if error.kind() != std::io::ErrorKind::PermissionDenied && error.raw_os_error() != Some(32)
        {
            return Err(format!(
                "unknown ignored write failed with unexpected error: {error}"
            ));
        }

        drop(baseline);
        mutate_oversized_file(&fixture, "target/cache/unknown.bin")?;
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .map_err(|err| format!("reopen ignored fixture after guard drop: {err}"))?;
        file.set_times(fs::FileTimes::new().set_modified(before_modified))
            .map_err(|err| format!("restore ignored fixture timestamp: {err}"))?;
        let after_metadata =
            fs::metadata(&path).map_err(|err| format!("reinspect ignored fixture: {err}"))?;
        let mut after_work = MAX_CAPTURE_TOTAL_WORK_BYTES;
        let after_probe = bounded_ignored_file_identity(&path, &after_metadata, &mut after_work)?;
        let after_full = Sha256::digest(
            fs::read(&path).map_err(|err| format!("read ignored fixture after: {err}"))?,
        );
        assert_eq!(before_probe, after_probe);
        assert_ne!(before_full, after_full);
        Ok(())
    }

    #[cfg(not(windows))]
    {
        mutate_oversized_file(&fixture, "target/cache/unknown.bin")?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
        assert_eq!(
            verdict.changed_paths,
            vec![
                "target/cache/unknown.bin".to_string(),
                "tests/pricing.rs".to_string()
            ]
        );
        assert!(verdict.violations.iter().any(|violation| {
            violation.kind == EditCageViolationKind::OutsideAllowedSurface
                && violation.path == "target/cache/unknown.bin"
        }));
        Ok(())
    }
}

#[test]
fn ignored_inventory_path_limit_fails_closed_for_ignored_entries() -> Result<(), String> {
    let ignored = b"target/a\0target/b\0target/c\0";
    let (inventory, ambiguous) = inventory_paths(&[], &[], ignored, 2, |_: &str, _: bool| false)?;
    assert!(ambiguous);
    assert_eq!(inventory.len(), 2);
    assert!(inventory.values().all(|ignored_path| *ignored_path));
    Ok(())
}

#[test]
fn ignored_sample_work_limit_fails_closed_before_sampling() -> Result<(), String> {
    let fixture = git_fixture("ignored-sample-work-budget")?;
    commit_target_ignore(&fixture)?;
    create_oversized_ignored_file(&fixture, "target/cache/preexisting.bin")?;
    let path = fixture.root.join("target/cache/preexisting.bin");
    let metadata =
        fs::symlink_metadata(&path).map_err(|err| format!("inspect ignored fixture: {err}"))?;
    let mut remaining_work = 1;
    let identity = bounded_ignored_file_identity(&path, &metadata, &mut remaining_work)?;
    assert_eq!(identity, WorktreeIdentity::Other);
    assert_eq!(remaining_work, 1);
    Ok(())
}

#[test]
fn ignored_sample_work_budget_is_cumulative_across_stability_passes() -> Result<(), String> {
    let fixture = git_fixture("ignored-cumulative-sample-work-budget")?;
    commit_target_ignore(&fixture)?;
    create_oversized_ignored_file(&fixture, "target/cache/preexisting.bin")?;
    let path = fixture.root.join("target/cache/preexisting.bin");
    let metadata =
        fs::symlink_metadata(&path).map_err(|err| format!("inspect ignored fixture: {err}"))?;

    let mut measuring_budget = u64::MAX;
    let expected = bounded_ignored_file_identity(&path, &metadata, &mut measuring_budget)?;
    assert_ne!(expected, WorktreeIdentity::Other);
    let one_pass_work = u64::MAX - measuring_budget;
    assert!(one_pass_work > 0);

    let mut cumulative_budget = one_pass_work * 2 - 1;
    assert_eq!(
        bounded_ignored_file_identity(&path, &metadata, &mut cumulative_budget)?,
        expected
    );
    assert_eq!(cumulative_budget, one_pass_work - 1);
    assert_eq!(
        bounded_ignored_file_identity(&path, &metadata, &mut cumulative_budget)?,
        WorktreeIdentity::Other
    );
    assert_eq!(cumulative_budget, one_pass_work - 1);
    Ok(())
}

fn build_output_policy() -> Result<EditCagePolicy, String> {
    let mut policy = policy()?;
    policy.ignored_build_output = Some(CagePathRule::subtree("target")?);
    Ok(policy)
}

#[test]
fn build_ignore_precondition_refuses_child_wildcards_with_reincluded_output() -> Result<(), String>
{
    for rule in [
        "/target/*\n!/target/keep.log\n",
        "/target/**\n!/target/keep.log\n",
    ] {
        let fixture = git_fixture("build-ignore-child-wildcard")?;
        write_fixture_file(&fixture, ".gitignore", rule)?;
        write_fixture_file(&fixture, "target/keep.log", "visible Cargo-root output\n")?;
        write_fixture_file(&fixture, ".git/empty-global-excludes", "")?;
        let excludes = fixture.root.join(".git/empty-global-excludes");
        let excludes = excludes
            .to_str()
            .ok_or("fixture exclude path is not UTF-8")?;
        git_ok(&fixture.root, &["config", "core.excludesFile", excludes])?;
        let listing = git_bytes(
            &fixture.root,
            &[
                "ls-files",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
                "target",
            ],
        )?;
        let paths = nul_records(&listing).collect::<Result<Vec<_>, _>>()?;
        if !paths.contains(&"target/keep.log") {
            return Err(format!(
                "fixture did not expose reincluded build output for {rule:?}"
            ));
        }
        match check_build_output_precondition(&fixture.root, &build_output_policy()?) {
            Ok(()) => return Err(format!("child wildcard unexpectedly admitted for {rule:?}")),
            // The hold is its own variant: callers never match wording.
            // Each caller appends its own rerun (#14394), so the detail
            // names no phase flag the `ripr repair` façade never takes.
            Err(BuildOutputPreconditionError::NotIgnored(detail)) => {
                if detail.contains("--phase") || detail.contains("rerun") {
                    return Err(format!("detail names a rerun: {detail}"));
                }
            }
            Err(error) => {
                return Err(format!(
                    "unexpected precondition failure for {rule:?}: {error:?}"
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn write_fixture_file(
    fixture: &GitFixture,
    rel: &str,
    contents: &str,
) -> Result<(), String> {
    let path = fixture.root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("create fixture parent {}: {err}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|err| format!("write fixture {}: {err}", path.display()))
}

const CARGO_BUILD_OUTPUT: [&str; 3] = [
    "target/debug/.fingerprint/pricing-1/invoked.timestamp",
    "target/debug/incremental/pricing-1/s-1/0.o",
    "target/debug/deps/pricing-1.d",
];

fn write_cargo_build_output(fixture: &GitFixture, generation: &str) -> Result<(), String> {
    for relative in CARGO_BUILD_OUTPUT {
        write_fixture_file(fixture, relative, generation)?;
    }
    Ok(())
}

/// On Windows a baseline holds a no-write authority on every ignored path
/// it does not expect to change (see `unknown_ignored_write_guard`), so the
/// cage refuses the write itself rather than reporting it afterwards.
#[cfg(windows)]
fn assert_write_refused_by_cage(fixture: &GitFixture, relative: &str) -> Result<(), String> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    match fs::write(fixture.root.join(relative), "rewritten") {
        Err(err) if err.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(()),
        other => Err(format!(
            "{relative}: expected the baseline's write guard to refuse the write, got {other:?}"
        )),
    }
}

fn python_fixture(name: &str, gitignore: &str) -> Result<(GitFixture, EditCagePolicy), String> {
    let fixture = git_fixture(name)?;
    write_fixture_file(&fixture, ".gitignore", gitignore)?;
    write_fixture_file(&fixture, "pricing.py", "def discount(q):\n    return q\n")?;
    write_fixture_file(
        &fixture,
        "tests/test_pricing.py",
        "def test_a():\n    pass\n",
    )?;
    git_ok(&fixture.root, &["add", "."])?;
    git_ok(&fixture.root, &["commit", "-qm", "python"])?;
    let policy = EditCagePolicy {
        selected_target: CagePathRule::exact("tests/test_pricing.py")?,
        allowed_edit_surface: vec![CagePathRule::exact("tests/test_pricing.py")?],
        forbidden_paths: vec![CagePathRule::exact("pricing.py")?],
        expected_operational_writes: vec![CagePathRule::subtree("target/ripr")?],
        ignored_build_output: None,
        untracked_build_lockfile: None,
        inline_test_module_target: false,
        external_test_file_target: false,
        declared_cargo_test_target: false,
        new_test_proposal: None,
    };
    Ok((fixture, policy))
}

const PYTHON_CACHE_FILES: [&str; 7] = [
    ".pytest_cache/.gitignore",
    ".pytest_cache/v/cache/lastfailed",
    "__pycache__/pricing.cpython-313.pyc",
    "tests/__pycache__/test_pricing.cpython-313-pytest-8.0.pyc",
    ".mypy_cache/3.13/meta.json",
    ".ruff_cache/CACHEDIR.TAG",
    ".coverage",
];

/// #10699: running the printed pytest command between the test edit and
/// `ripr continue` writes caches that are not an attempt edit, whether or
/// not the repository ignores them.
#[test]
fn python_cache_exemption_test_run_caches_are_not_an_attempt_edit() -> Result<(), String> {
    let ignores = "__pycache__/\n.pytest_cache/\n.mypy_cache/\n.ruff_cache/\n.coverage\n";
    for (name, gitignore) in [("ignored", ignores), ("not-ignored", "target/\n")] {
        let (fixture, policy) = python_fixture(&format!("python-cache-{name}"), gitignore)?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        write_fixture_file(
            &fixture,
            "tests/test_pricing.py",
            "def test_a():\n    assert 1\n",
        )?;
        for cache in PYTHON_CACHE_FILES {
            write_fixture_file(&fixture, cache, "cache")?;
        }
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{name}: {verdict:?}"
        );
        assert_eq!(
            verdict.changed_paths,
            vec!["tests/test_pricing.py".to_string()],
            "{name}"
        );
    }
    Ok(())
}

/// Vitest cache writes after the verdict are not drift for a TypeScript
/// repair (#11534); every other path keeps its reading.
#[test]
fn typescript_vitest_cache_is_not_later_drift_but_other_paths_are() -> Result<(), String> {
    let (_fixture, mut policy) = python_fixture("ts-cache-later", "")?;
    policy.selected_target = CagePathRule::exact("test/pricing.test.ts")?;
    policy.allowed_edit_surface = vec![CagePathRule::exact("test/pricing.test.ts")?];
    assert!(policy.expects_typescript_test_runner_caches());
    let bound = vec![AttemptPathChange::modified("test/pricing.test.ts")];
    let project = |policy: &EditCagePolicy, extra: &[&str], bound_paths: &[String]| {
        let mut changes = bound.clone();
        changes.extend(extra.iter().map(|path| AttemptPathChange::added(*path)));
        without_later_operational_writes(
            policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes,
            },
            bound_paths,
        )
        .changes
    };
    let caches = [
        "node_modules/.vitest-cache/abc",
        "node_modules/.vite/vitest/x/results.json",
        "packages/app/node_modules/.vitest-cache/CACHEDIR.TAG",
    ];
    assert_eq!(project(&policy, &caches, &[]), bound);
    // A cache path the verdict already bound stays part of the delta.
    let bound_cache = vec!["node_modules/.vitest-cache/abc".to_string()];
    assert_eq!(project(&policy, &caches[..1], &bound_cache).len(), 2);
    for other in [
        "node_modules/pkg/index.js",
        "node_modules/.vitest-cache",
        "node_modules/.vite",
        "vendor/.vitest-cache/abc",
        "src/pricing.ts",
    ] {
        assert_eq!(project(&policy, &[other], &[]).len(), 2, "{other}");
    }
    // Only a TypeScript or JavaScript repair carries the reading.
    policy.selected_target = CagePathRule::exact("tests/test_pricing.py")?;
    assert!(!policy.expects_typescript_test_runner_caches());
    assert_eq!(project(&policy, &caches[..1], &[]).len(), 2);
    Ok(())
}

/// #17725: the live cage's Vitest path shape. The capture applies it only to
/// Git-ignored, untracked paths of a TypeScript/JavaScript repair; the shape
/// itself never matches a dependency's own files or the bare directories.
#[test]
fn live_cage_vitest_cache_shape_matches_only_runner_cache_files() {
    for cache in [
        "node_modules/.vitest-cache/abc",
        "node_modules/.vite/vitest/x/results.json",
        "packages/app/node_modules/.vitest-cache/CACHEDIR.TAG",
        "node_modules/.vitest/.vitest-secret-token",
    ] {
        assert!(is_ignored_vitest_cache_path(cache), "{cache}");
    }
    for other in [
        "node_modules/pkg/index.js",
        "node_modules/.vitest-cache",
        "node_modules/.vite",
        "node_modules/.vitest/other",
        "vendor/.vitest-cache/abc",
        ".vite/vitest/results.json",
        "src/pricing.ts",
        "test/pricing.test.ts",
    ] {
        assert!(!is_ignored_vitest_cache_path(other), "{other}");
    }
}

/// A `.pyi` selected target is a Python repair too: the same caches are
/// expected output.
#[test]
fn python_cache_exemption_stub_selected_target_also_expects_test_run_caches() -> Result<(), String>
{
    let (fixture, mut policy) = python_fixture("python-cache-pyi", "")?;
    write_fixture_file(
        &fixture,
        "tests/test_pricing.pyi",
        "def test_a() -> None: ...\n",
    )?;
    git_ok(&fixture.root, &["add", "."])?;
    git_ok(&fixture.root, &["commit", "-qm", "stub"])?;
    policy.selected_target = CagePathRule::exact("tests/test_pricing.pyi")?;
    policy.allowed_edit_surface = vec![CagePathRule::exact("tests/test_pricing.pyi")?];
    assert!(policy.expects_python_tool_caches());
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    write_fixture_file(
        &fixture,
        "tests/test_pricing.pyi",
        "def test_a() -> int: ...\n",
    )?;
    write_fixture_file(&fixture, "__pycache__/pricing.cpython-313.pyc", "cache")?;
    write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );
    assert_eq!(
        verdict.changed_paths,
        vec!["tests/test_pricing.pyi".to_string()]
    );
    Ok(())
}

/// Run the Python fixture: capture, write `files`, evaluate.
fn python_verdict(
    name: &str,
    gitignore: &str,
    files: &[(&str, &str)],
) -> Result<EditCageVerdict, String> {
    let (fixture, policy) = python_fixture(name, gitignore)?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    for (path, text) in files {
        write_fixture_file(&fixture, path, text)?;
    }
    evaluate_repository_edit_cage(&baseline)
}

fn assert_violates(verdict: &EditCageVerdict, paths: &[&str]) {
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Violated,
        "{verdict:?}"
    );
    for path in paths {
        assert!(
            verdict.violations.iter().any(|v| v.path == *path),
            "{path}: {verdict:?}"
        );
    }
}

/// Negative control for #10699: a production edit alongside cache output
/// still violates.
#[test]
fn python_cache_exemption_does_not_hide_a_production_edit() -> Result<(), String> {
    let verdict = python_verdict(
        "python-cache-prod",
        "__pycache__/\n",
        &[
            ("__pycache__/pricing.pyc", "cache"),
            ("pricing.py", "def discount(q):\n    return 0\n"),
        ],
    )?;
    assert_violates(&verdict, &["pricing.py"]);
    Ok(())
}

/// Negative control for #10699: new source files and misplaced
/// cache-looking names are not caches, including a sourceless root-level
/// `.pyc` (importable) and source inside a tool-cache directory.
#[test]
fn python_cache_exemption_does_not_hide_importable_or_misplaced_files() -> Result<(), String> {
    let verdict = python_verdict(
        "python-cache-source",
        "",
        &[
            ("helpers/pytest_cache.py", "x = 1\n"),
            ("subdir/.coverage", "not root data"),
            ("foo.pyc", "sourceless bytecode"),
            ("helpers/foo.pyo", "sourceless bytecode"),
            (".pytest_cache/evil.py", "x = 1\n"),
            (".mypy_cache/evil.pyi", "x: int\n"),
            (".pytest_cache/x.pyc", "bytecode"),
            (".ruff_cache/ext.so", "binary"),
            (".mypy_cache/ext.pyd", "binary"),
            (".pytest_cache/hook.pth", "import os"),
        ],
    )?;
    assert_violates(
        &verdict,
        &[
            "helpers/pytest_cache.py",
            "subdir/.coverage",
            "foo.pyc",
            "helpers/foo.pyo",
            ".pytest_cache/evil.py",
            ".mypy_cache/evil.pyi",
            ".pytest_cache/x.pyc",
            ".ruff_cache/ext.so",
            ".mypy_cache/ext.pyd",
            ".pytest_cache/hook.pth",
        ],
    );
    Ok(())
}

/// Positive controls for #10699: coverage data variants, a nested tool
/// cache directory and `.pyo` bytecode are test-run output.
#[test]
fn python_cache_exemption_covers_coverage_variants_nested_caches_and_pyo() -> Result<(), String> {
    let verdict = python_verdict(
        "python-cache-positive",
        "",
        &[
            ("tests/test_pricing.py", "def test_a():\n    assert 1\n"),
            (".coverage.host.1234.abc", "data"),
            ("a/.pytest_cache/v/cache/nodeids", "[]"),
            ("tests/__pycache__/test_pricing.cpython-313.pyo", "cache"),
        ],
    )?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );
    Ok(())
}

fn ignored_inventory_bytes(paths: &[&str]) -> Vec<u8> {
    paths
        .iter()
        .flat_map(|path| path.bytes().chain(std::iter::once(b'\0')))
        .collect()
}

/// #10801: ignored Python cache paths are exempt before the capture cap, so
/// a large `__pycache__` tree does not make the cage incomparable.
#[test]
fn python_tool_cache_exemption_skips_ignored_paths_before_capture_cap() -> Result<(), String> {
    let ignored = ignored_inventory_bytes(&[
        "__pycache__/a.pyc",
        "__pycache__/b.pyc",
        "__pycache__/c.pyc",
    ]);
    const CAP: usize = 2;
    let (_, ambiguous_without_exemption) =
        inventory_paths(&[], &[], &ignored, CAP, |_: &str, _: bool| false)?;
    assert!(ambiguous_without_exemption);
    let (inventory, ambiguous_with_exemption) =
        inventory_paths(&[], &[], &ignored, CAP, |path: &str, _: bool| {
            is_python_tool_cache(path)
        })?;
    assert!(!ambiguous_with_exemption);
    assert!(inventory.is_empty());
    Ok(())
}

/// #10801: hypothesis, htmlcov and root coverage.xml are test-run output;
/// nested coverage.xml and importable source inside a cache dir stay observed.
#[test]
fn python_tool_cache_extended_directories_and_root_coverage_xml() -> Result<(), String> {
    assert!(is_python_tool_cache(".hypothesis/examples/x"));
    assert!(is_python_tool_cache("htmlcov/index.html"));
    assert!(is_python_tool_cache("coverage.xml"));
    assert!(!is_python_tool_cache("pkg/coverage.xml"));
    assert!(!is_python_tool_cache(".hypothesis/evil.py"));

    let verdict = python_verdict(
        "python-cache-extended",
        "",
        &[
            (".hypothesis/examples/x", "data"),
            ("htmlcov/index.html", "<html></html>"),
            ("coverage.xml", "<coverage></coverage>"),
            ("tests/test_pricing.py", "def test_a():\n    assert 1\n"),
        ],
    )?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );

    assert_violates(
        &python_verdict(
            "python-cache-nested-coverage-xml",
            "",
            &[("pkg/coverage.xml", "x")],
        )?,
        &["pkg/coverage.xml"],
    );
    assert_violates(
        &python_verdict(
            "python-cache-hypothesis-source",
            "",
            &[(".hypothesis/evil.py", "x = 1\n")],
        )?,
        &[".hypothesis/evil.py"],
    );
    Ok(())
}

/// #10801: a tracked hypothesis example file stays observed like other caches.
#[test]
fn python_tool_cache_exemption_keeps_tracked_hypothesis_file_observed() -> Result<(), String> {
    let (fixture, policy) = python_fixture("python-cache-tracked-hypothesis", "")?;
    write_fixture_file(&fixture, ".hypothesis/examples/tracked", "v1")?;
    git_ok(&fixture.root, &["add", "-f", "."])?;
    git_ok(
        &fixture.root,
        &["commit", "-qm", "track hypothesis example"],
    )?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    write_fixture_file(&fixture, ".hypothesis/examples/tracked", "v2")?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_violates(&verdict, &[".hypothesis/examples/tracked"]);
    Ok(())
}

/// #10801: what a reused tox environment was measured writing, its step logs
/// and pytest cache, is run output, including a log replaced or removed.
#[test]
fn python_env_exemption_covers_reused_tox_run_output() -> Result<(), String> {
    let (fixture, policy) = python_fixture("python-env-positive", ".tox/\n")?;
    write_fixture_file(&fixture, ".tox/py/log/1-commands[0].log", "first")?;
    write_fixture_file(&fixture, ".tox/py/log/2-old.log", "old")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    write_fixture_file(&fixture, ".tox/py/log/1-commands[0].log", "second run")?;
    fs::remove_file(fixture.root.join(".tox/py/log/2-old.log"))
        .map_err(|err| format!("remove: {err}"))?;
    for path in [
        ".tox/py/log/2-new.log",
        ".tox/.pkg/log/1-_optional_hooks.log",
        ".tox/py/.pytest_cache/v/cache/nodeids",
    ] {
        write_fixture_file(&fixture, path, "x")?;
    }
    write_fixture_file(
        &fixture,
        "tests/test_pricing.py",
        "def test_a():\n    assert 1\n",
    )?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );
    Ok(())
}

/// #10801: a `.tox` log Git does not ignore stays observed.
#[test]
fn python_env_exemption_keeps_non_ignored_files_observed() -> Result<(), String> {
    assert_violates(
        &python_verdict("python-env-not-ignored", "", &[(".tox/py/log/a.log", "x")])?,
        &[".tox/py/log/a.log"],
    );
    Ok(())
}

/// #10801: everything off the allowlist stays observed even when ignored,
/// including a `.tox` below the root that ignores itself.
#[test]
fn python_env_exemption_keeps_everything_off_the_allowlist_observed() -> Result<(), String> {
    let observed = [
        ".tox/py/lib/python3.13/site-packages/mod.py",
        ".tox/py/lib/python3.13/site-packages/upper.PY",
        ".tox/py/lib/python3.13/site-packages/gui.pyw",
        ".tox/py/lib/python3.13/site-packages/numpy.libs/libgfortran-x.so.5.0.0",
        ".tox/py/lib/python3.13/site-packages/demo-0.dist-info/entry_points.txt",
        ".tox/py/lib/python3.13/site-packages/demo/data.json",
        ".tox/py/lib/python3.13/site-packages/demo.whl",
        ".tox/py/python.exe",
        ".tox/py/ext.dll",
        ".tox/py/ext.dylib",
        ".tox/py/run.sh",
        ".tox/py/pyvenv.cfg",
        ".tox/py/bin/pytest",
        ".tox/py/Scripts/pytest.exe",
        ".tox/py/.tox-info.json",
        ".tox/py/tmp/out.txt",
        ".tox/py/log/run.sh",
        ".tox/py/log/module.py",
        ".tox/py/log/upper.LOG",
        ".tox/py/log/nested/a.log",
        ".tox/py/a.log",
        ".tox/log/a.log",
        ".tox/.pkg/dist/demo-0.tar.gz",
        ".TOX/other/log/a.log",
        ".nox/tests/log/a.log",
        ".nox/tests/tmp/out.txt",
        "tox/py/log/a.log",
        "pkg/.tox/py/log/a.log",
    ];
    // `.TOX` is `.tox` itself on a case-insensitive file system.
    let observed = observed
        .into_iter()
        .filter(|path| cfg!(not(any(windows, target_os = "macos"))) || !path.starts_with(".TOX"))
        .collect::<Vec<_>>();
    let mut files = observed.iter().map(|path| (*path, "x")).collect::<Vec<_>>();
    files.push(("pkg/.tox/.gitignore", "*\n"));
    assert_violates(
        &python_verdict("python-env-off-list", ".tox/\n.TOX/\n.nox/\ntox/\n", &files)?,
        &observed,
    );
    Ok(())
}

/// #10801: a symlinked file, a symlinked environment or package directory and
/// an executable never pass as run output, whatever they are named.
#[cfg(unix)]
#[test]
fn python_env_exemption_never_covers_links_or_executables() -> Result<(), String> {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    let external = external_fixture("python-env-link")?;
    fs::create_dir_all(external.root.join("log")).map_err(|err| format!("mkdir: {err}"))?;
    fs::write(external.root.join("log/a.log"), "outside").map_err(|err| format!("write: {err}"))?;
    // The log-dir, env-dir and package-dir subcases stay observed because Git
    // lists the symlinked directory itself, which is off the allowlist. Only
    // the `file` subcase and the direct `PlainDataFiles` assertions below
    // exercise the link check.
    for (name, link, target) in [
        ("file", ".tox/py/log/a.log", external.root.join("log/a.log")),
        ("log-dir", ".tox/py/log", external.root.join("log")),
        ("env-dir", ".tox/py", external.root.clone()),
        (
            "package-dir",
            ".tox/py/lib/python3.13/site-packages/newpkg",
            external.root.clone(),
        ),
    ] {
        let (fixture, policy) = python_fixture(&format!("python-env-link-{name}"), ".tox/\n")?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        let link_path = fixture.root.join(link);
        let parent = link_path.parent().ok_or("link has no parent")?;
        fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
        symlink(target, &link_path).map_err(|err| format!("symlink: {err}"))?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_ne!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{name}: {verdict:?}"
        );
        assert!(
            verdict.changed_paths.iter().any(|path| path == link),
            "{name}: {verdict:?}"
        );
    }

    // A path reached through a linked ancestor is not plain either.
    let (fixture, _) = python_fixture("python-env-linked-ancestor", ".tox/\n")?;
    write_fixture_file(&fixture, ".tox/py/log/a.log", "x")?;
    let plain_data = PlainDataFiles::new(&fixture.root);
    assert!(plain_data.contains(".tox/py/log/a.log"));
    symlink(
        fixture.root.join(".tox/py"),
        fixture.root.join(".tox/linked"),
    )
    .map_err(|err| format!("symlink: {err}"))?;
    assert!(!plain_data.contains(".tox/linked/log/a.log"));

    let (fixture, policy) = python_fixture("python-env-executable", ".tox/\n")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    write_fixture_file(&fixture, ".tox/py/log/a.log", "#!/bin/sh\n")?;
    fs::set_permissions(
        fixture.root.join(".tox/py/log/a.log"),
        fs::Permissions::from_mode(0o755),
    )
    .map_err(|err| format!("chmod: {err}"))?;
    assert_violates(
        &evaluate_repository_edit_cage(&baseline)?,
        &[".tox/py/log/a.log"],
    );
    Ok(())
}

/// #23046: a link or an executable named like a cache file, and a cache
/// directory that is a link, are not what a test run writes. They are
/// reported when they appear and when they replace a plain cache file.
#[cfg(unix)]
#[test]
fn python_cache_exemption_never_covers_links_or_executables() -> Result<(), String> {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    let external = external_fixture("python-cache-link")?;
    fs::write(external.root.join("data"), "outside").map_err(|err| format!("write: {err}"))?;
    for ignored in ["", ".pytest_cache/\n.hypothesis\nhtmlcov/\n__pycache__/\n"] {
        for (path, target) in [
            (".pytest_cache/x", Some("data")),
            ("__pycache__/pricing.cpython-313.pyc", Some("data")),
            (".hypothesis", Some("")),
            ("htmlcov/run", None),
        ] {
            let (fixture, policy) = python_fixture("python-cache-link", ignored)?;
            write_fixture_file(&fixture, "htmlcov/index.html", "<html></html>")?;
            if path == "htmlcov/run" {
                write_fixture_file(&fixture, path, "plain")?;
            }
            let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
            let full = fixture.root.join(path);
            if let Some(target) = target {
                let parent = full.parent().ok_or("link has no parent")?;
                fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
                symlink(external.root.join(target), &full)
                    .map_err(|err| format!("symlink: {err}"))?;
            } else {
                write_fixture_file(&fixture, path, "#!/bin/sh\n")?;
                fs::set_permissions(&full, fs::Permissions::from_mode(0o755))
                    .map_err(|err| format!("chmod: {err}"))?;
            }
            let verdict = evaluate_repository_edit_cage(&baseline)?;
            assert_ne!(
                verdict.status,
                EditCageVerdictStatus::Compliant,
                "{path} ignored={ignored:?}: {verdict:?}"
            );
            assert_eq!(verdict.changed_paths, [path], "ignored={ignored:?}");
        }
    }
    Ok(())
}

/// #23046: where Git does not record executable bits, as on a Windows drive
/// under WSL, every file can carry one, and the cache stays exempt.
#[cfg(unix)]
#[test]
fn python_cache_exemption_ignores_executable_bits_git_does_not_record() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;

    for (mode, expected) in [
        ("false", EditCageVerdictStatus::Compliant),
        ("true", EditCageVerdictStatus::Violated),
    ] {
        let (fixture, policy) = python_fixture("python-cache-file-mode", "")?;
        git_ok(&fixture.root, &["config", "core.fileMode", mode])?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
        fs::set_permissions(
            fixture.root.join(".pytest_cache/v/cache/lastfailed"),
            fs::Permissions::from_mode(0o777),
        )
        .map_err(|err| format!("chmod: {err}"))?;
        write_fixture_file(
            &fixture,
            "tests/test_pricing.py",
            "def test_a():\n    assert 1\n",
        )?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, expected, "{mode}: {verdict:?}");
    }
    Ok(())
}

/// #10801: a baseline saved before the exemption lists ignored tox logs that
/// the filtered after-capture omits; they must not read as deletions.
#[test]
fn python_env_exemption_normalizes_legacy_baselines() -> Result<(), String> {
    let (fixture, policy) = python_fixture("python-env-legacy", ".tox/\n")?;
    write_fixture_file(&fixture, ".tox/py/log/a.log", "kept")?;
    write_fixture_file(&fixture, ".tox/py/log/b.log", "removed")?;
    write_fixture_file(&fixture, ".tox/py/notes.txt", "observed")?;
    let mut legacy_policy = policy.clone();
    legacy_policy.selected_target = CagePathRule::exact("tests/pricing.rs")?;
    let mut baseline = capture_attempt_baseline(&fixture.root, &legacy_policy)?;
    assert!(baseline.paths.contains_key(".tox/py/log/a.log"));
    baseline.policy = policy;
    // A baseline read back from disk, as a later `ripr` run does. The captured
    // one holds its files open on Windows, which refuses the removals below.
    let saved = serde_json::to_string(&baseline).map_err(|err| format!("save baseline: {err}"))?;
    drop(baseline);
    let baseline: AttemptBaseline =
        serde_json::from_str(&saved).map_err(|err| format!("load baseline: {err}"))?;
    fs::remove_file(fixture.root.join(".tox/py/log/b.log"))
        .map_err(|err| format!("remove: {err}"))?;
    write_fixture_file(
        &fixture,
        "tests/test_pricing.py",
        "def test_a():\n    assert 1\n",
    )?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );

    fs::remove_file(fixture.root.join(".tox/py/notes.txt"))
        .map_err(|err| format!("remove: {err}"))?;
    assert_violates(
        &evaluate_repository_edit_cage(&baseline)?,
        &[".tox/py/notes.txt"],
    );
    Ok(())
}

/// #10801: an executable ignored log in a saved baseline is not run output, so
/// removing it is still reported.
#[cfg(unix)]
#[test]
fn python_env_exemption_keeps_removed_legacy_executable_observed() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;

    let (fixture, policy) = python_fixture("python-env-legacy-executable", ".tox/\n")?;
    write_fixture_file(&fixture, ".tox/py/log/a.log", "#!/bin/sh\n")?;
    fs::set_permissions(
        fixture.root.join(".tox/py/log/a.log"),
        fs::Permissions::from_mode(0o755),
    )
    .map_err(|err| format!("chmod: {err}"))?;
    let mut legacy_policy = policy.clone();
    legacy_policy.selected_target = CagePathRule::exact("tests/pricing.rs")?;
    let mut baseline = capture_attempt_baseline(&fixture.root, &legacy_policy)?;
    assert!(baseline.paths.contains_key(".tox/py/log/a.log"));
    baseline.policy = policy;
    fs::remove_file(fixture.root.join(".tox/py/log/a.log"))
        .map_err(|err| format!("remove: {err}"))?;
    assert_violates(
        &evaluate_repository_edit_cage(&baseline)?,
        &[".tox/py/log/a.log"],
    );
    Ok(())
}

/// #10801: a tracked file under `.tox` stays observed even when an ignore
/// rule also matches it.
#[test]
fn python_env_exemption_keeps_tracked_tox_file_observed() -> Result<(), String> {
    let (fixture, policy) = python_fixture("python-env-tracked", ".tox/\n")?;
    write_fixture_file(&fixture, ".tox/py/log/a.log", "v1")?;
    git_ok(&fixture.root, &["add", "-f", ".tox/py/log/a.log"])?;
    git_ok(&fixture.root, &["commit", "-qm", "track tox log"])?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    write_fixture_file(&fixture, ".tox/py/log/a.log", "v2")?;
    assert_violates(
        &evaluate_repository_edit_cage(&baseline)?,
        &[".tox/py/log/a.log"],
    );

    // Dropped from the index during the attempt, it is untracked and ignored
    // afterwards, but the baseline saw it tracked.
    git_ok(
        &fixture.root,
        &["rm", "--cached", "-q", ".tox/py/log/a.log"],
    )?;
    write_fixture_file(&fixture, ".tox/py/log/a.log", "v3")?;
    assert_violates(
        &evaluate_repository_edit_cage(&baseline)?,
        &[".tox/py/log/a.log"],
    );
    Ok(())
}

/// Deleting an untracked cache file present at baseline is not an edit.
#[test]
fn python_cache_exemption_ignores_deleting_an_untracked_cache_file() -> Result<(), String> {
    let (fixture, policy) = python_fixture("python-cache-delete", "")?;
    write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    fs::remove_file(fixture.root.join(".pytest_cache/v/cache/lastfailed"))
        .map_err(|err| format!("remove cache file: {err}"))?;
    write_fixture_file(
        &fixture,
        "tests/test_pricing.py",
        "def test_a():\n    assert 1\n",
    )?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );
    Ok(())
}

/// Negative control for #10699: a tracked file with a cache-like name
/// stays observed.
#[test]
fn python_cache_exemption_keeps_tracked_cache_named_files_observed() -> Result<(), String> {
    let (fixture, policy) = python_fixture("python-cache-tracked", "")?;
    write_fixture_file(&fixture, "tests/__pycache__/fixture.pyc", "v1")?;
    git_ok(&fixture.root, &["add", "-f", "."])?;
    git_ok(&fixture.root, &["commit", "-qm", "track pyc"])?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    write_fixture_file(&fixture, "tests/__pycache__/fixture.pyc", "v2")?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_violates(&verdict, &["tests/__pycache__/fixture.pyc"]);
    Ok(())
}

/// A baseline saved by a binary that predates the exemption still lists
/// untracked cache files; the filtered after-capture omits them, which must
/// not read as deletions (#10699). A tracked cache-shaped file deleted
/// stays a violation.
#[test]
fn python_cache_exemption_normalizes_legacy_baselines() -> Result<(), String> {
    let (fixture, policy) = python_fixture("python-cache-legacy", "")?;
    write_fixture_file(&fixture, "tests/__pycache__/tracked.pyc", "v1")?;
    git_ok(&fixture.root, &["add", "-f", "."])?;
    git_ok(&fixture.root, &["commit", "-qm", "track pyc"])?;
    write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
    write_fixture_file(&fixture, "__pycache__/x.cpython-313.pyc", "cache")?;
    // Old-style capture: a non-Python target keeps the cache entries.
    let mut legacy_policy = policy.clone();
    legacy_policy.selected_target = CagePathRule::exact("tests/pricing.rs")?;
    let mut baseline = capture_attempt_baseline(&fixture.root, &legacy_policy)?;
    assert!(
        baseline
            .paths
            .contains_key(".pytest_cache/v/cache/lastfailed")
    );
    assert!(baseline.paths.contains_key("__pycache__/x.cpython-313.pyc"));
    baseline.policy = policy;
    let baseline: AttemptBaseline = serde_json::from_str(
        &serde_json::to_string(&baseline).map_err(|err| format!("serialize: {err}"))?,
    )
    .map_err(|err| format!("deserialize: {err}"))?;

    fs::remove_file(fixture.root.join(".pytest_cache/v/cache/lastfailed"))
        .map_err(|err| format!("remove: {err}"))?;
    fs::remove_file(fixture.root.join("__pycache__/x.cpython-313.pyc"))
        .map_err(|err| format!("remove: {err}"))?;
    write_fixture_file(
        &fixture,
        "tests/test_pricing.py",
        "def test_a():\n    assert 1\n",
    )?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );

    fs::remove_file(fixture.root.join("tests/__pycache__/tracked.pyc"))
        .map_err(|err| format!("remove tracked: {err}"))?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_violates(&verdict, &["tests/__pycache__/tracked.pyc"]);
    Ok(())
}

/// The delta-level skip gate (#10699) applies only to paths untracked on
/// both sides: a cache-shaped file untracked at baseline that the agent
/// then force-adds to the index is observed, and a modified legacy cache
/// file is not reported either.
#[test]
fn python_cache_exemption_skip_gate_observes_a_force_added_cache_file() -> Result<(), String> {
    let (fixture, policy) = python_fixture("python-cache-force-add", "")?;
    write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
    write_fixture_file(&fixture, "__pycache__/legacy.cpython-313.pyc", "v1")?;
    let mut legacy_policy = policy.clone();
    legacy_policy.selected_target = CagePathRule::exact("tests/pricing.rs")?;
    let mut baseline = capture_attempt_baseline(&fixture.root, &legacy_policy)?;
    baseline.policy = policy;

    write_fixture_file(&fixture, "__pycache__/legacy.cpython-313.pyc", "v2")?;
    write_fixture_file(
        &fixture,
        "tests/test_pricing.py",
        "def test_a():\n    assert 1\n",
    )?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );

    git_ok(
        &fixture.root,
        &["add", "-f", ".pytest_cache/v/cache/lastfailed"],
    )?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_violates(&verdict, &[".pytest_cache/v/cache/lastfailed"]);
    Ok(())
}

/// Negative control for #10699: a Rust repair does not get the Python
/// exemption.
#[test]
fn python_cache_exemption_does_not_apply_to_a_rust_repair() -> Result<(), String> {
    let (fixture, mut policy) = python_fixture("python-cache-rust", "")?;
    policy.selected_target = CagePathRule::exact("tests/pricing.rs")?;
    policy.allowed_edit_surface = vec![CagePathRule::exact("tests/pricing.rs")?];
    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    write_fixture_file(&fixture, "__pycache__/pricing.pyc", "cache")?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_violates(&verdict, &["__pycache__/pricing.pyc"]);
    Ok(())
}

#[test]
fn declared_cargo_build_output_rewrite_is_not_an_attempt_edit() -> Result<(), String> {
    let fixture = git_fixture("build-output-rewrite")?;
    commit_target_ignore(&fixture)?;
    write_cargo_build_output(&fixture, "baseline build")?;

    let declared = capture_attempt_baseline(&fixture.root, &build_output_policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    write_cargo_build_output(&fixture, "rebuilt by cargo test")?;
    write_fixture_file(&fixture, "target/debug/deps/pricing-2", "new test binary")?;
    write_fixture_file(&fixture, "target/ripr/reports/agent-receipt.json", "{}")?;

    let verdict = evaluate_repository_edit_cage(&declared)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );
    // The command-owned `target/ripr` write is still observed inside the
    // declared build-output subtree.
    assert_eq!(
        verdict.changed_paths,
        vec![
            "target/ripr/reports/agent-receipt.json".to_string(),
            "tests/pricing.rs".to_string(),
        ]
    );

    // Alternate proof: the same rebuild under a policy that declares no
    // build output is caged, so the declaration is what admits it. It is a
    // separate attempt from the baseline build, because on Windows an
    // undeclared baseline refuses the rebuild's writes while it is held.
    drop(declared);
    write_cargo_build_output(&fixture, "baseline build")?;
    fs::write(fixture.root.join("tests/pricing.rs"), "fn boundary() {}\n")
        .map_err(|err| format!("reset selected test before undeclared capture: {err}"))?;
    git_ok(&fixture.root, &["checkout", "--", "tests/pricing.rs"])?;
    let undeclared = capture_attempt_baseline(&fixture.root, &policy()?)?;
    #[cfg(windows)]
    for relative in CARGO_BUILD_OUTPUT {
        assert_write_refused_by_cage(&fixture, relative)?;
    }
    #[cfg(not(windows))]
    {
        write_cargo_build_output(&fixture, "rebuilt by cargo test")?;
        write_fixture_file(
            &fixture,
            "target/debug/deps/pricing-2",
            "second test binary",
        )?;
        let caged = evaluate_repository_edit_cage(&undeclared)?;
        assert_eq!(caged.status, EditCageVerdictStatus::Violated, "{caged:?}");
        for relative in CARGO_BUILD_OUTPUT
            .iter()
            .copied()
            .chain(["target/debug/deps/pricing-2"])
        {
            assert!(
                caged.violations.iter().any(|violation| {
                    violation.kind == EditCageViolationKind::OutsideAllowedSurface
                        && violation.path == relative
                }),
                "undeclared build output {relative} must be a violation: {caged:?}"
            );
        }
    }
    drop(undeclared);
    Ok(())
}

#[test]
fn declared_build_output_does_not_hide_other_writes() -> Result<(), String> {
    let fixture = git_fixture("build-output-boundary")?;
    // Only `target/debug/` and `notes.log` are ignored, so `target/notes.rs`
    // is an untracked-not-ignored path inside the build-output subtree.
    fs::write(
        fixture.root.join(".gitignore"),
        "target/debug/\nnotes.log\n",
    )
    .map_err(|err| format!("write ignore rules: {err}"))?;
    git_ok(&fixture.root, &["add", ".gitignore"])?;
    git_ok(&fixture.root, &["commit", "-qm", "ignore build output"])?;
    write_cargo_build_output(&fixture, "baseline build")?;
    write_fixture_file(&fixture, "target/debug/forbidden/state", "baseline")?;
    let mut policy = build_output_policy()?;
    policy
        .forbidden_paths
        .push(CagePathRule::subtree("target/debug/forbidden")?);

    let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    write_cargo_build_output(&fixture, "rebuilt by cargo test")?;
    write_fixture_file(&fixture, "notes.log", "ignored but not build output")?;
    write_fixture_file(&fixture, "target/notes.rs", "untracked, not ignored")?;
    // A forbidden ignored file inside the declared subtree stays caged: on
    // Windows the baseline refuses the write, elsewhere it is reported.
    #[cfg(windows)]
    assert_write_refused_by_cage(&fixture, "target/debug/forbidden/state")?;
    #[cfg(not(windows))]
    write_fixture_file(&fixture, "target/debug/forbidden/state", "rewritten")?;
    fs::write(fixture.root.join("src/pricing.rs"), "pub fn changed() {}\n")
        .map_err(|err| format!("write tracked source: {err}"))?;

    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Violated,
        "{verdict:?}"
    );
    let mut expected_changed = vec![
        "notes.log",
        "src/pricing.rs",
        "target/debug/forbidden/state",
        "target/notes.rs",
        "tests/pricing.rs",
    ];
    let mut expected_violations = vec![
        (EditCageViolationKind::OutsideAllowedSurface, "notes.log"),
        (
            EditCageViolationKind::OutsideAllowedSurface,
            "target/notes.rs",
        ),
        (EditCageViolationKind::ForbiddenPath, "src/pricing.rs"),
        (
            EditCageViolationKind::ForbiddenPath,
            "target/debug/forbidden/state",
        ),
    ];
    if cfg!(windows) {
        expected_changed.retain(|path| *path != "target/debug/forbidden/state");
        expected_violations.retain(|(_, path)| *path != "target/debug/forbidden/state");
    }
    assert_eq!(verdict.changed_paths, expected_changed);
    for (kind, path) in expected_violations {
        assert!(
            verdict
                .violations
                .iter()
                .any(|violation| violation.kind == kind && violation.path == path),
            "{path} must remain a {kind:?} violation: {verdict:?}"
        );
    }
    Ok(())
}

#[test]
fn wildcard_rule_inside_build_output_disables_the_exclusion() -> Result<(), String> {
    let fixture = git_fixture("build-output-wildcard")?;
    commit_target_ignore(&fixture)?;
    write_cargo_build_output(&fixture, "baseline build")?;
    let mut policy = build_output_policy()?;
    let exclusive = String::from_utf8(ignored_inventory(&fixture.root, &policy)?)
        .map_err(|err| format!("ignored listing is not UTF-8: {err}"))?;
    assert!(!exclusive.contains("target/debug/"), "{exclusive:?}");

    policy
        .forbidden_paths
        .push(CagePathRule::subtree("target/debug/[x]")?);
    let listing = String::from_utf8(ignored_inventory(&fixture.root, &policy)?)
        .map_err(|err| format!("ignored listing is not UTF-8: {err}"))?;
    for relative in CARGO_BUILD_OUTPUT {
        assert!(
            listing.split('\0').any(|record| record == relative),
            "{relative} must be listed when the exclusion is disabled: {listing:?}"
        );
    }
    Ok(())
}

#[test]
fn ignored_build_output_policy_shape_is_validated_and_optional() -> Result<(), String> {
    let mut inside = build_output_policy()?;
    inside.ignored_build_output = Some(CagePathRule::subtree("tests")?);
    let mut exact = build_output_policy()?;
    exact.ignored_build_output = Some(CagePathRule::exact("target")?);
    for invalid_policy in [inside, exact] {
        let verdict = evaluate_edit_cage(
            &invalid_policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![AttemptPathChange::modified("tests/pricing.rs")],
            },
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
        assert!(
            verdict
                .violations
                .iter()
                .any(|violation| violation.kind == EditCageViolationKind::InvalidPolicy),
            "{verdict:?}"
        );
    }

    // Baselines captured before the field existed keep observing every
    // ignored path, and an undeclared policy serializes without it.
    let mut legacy =
        serde_json::to_value(policy()?).map_err(|err| format!("serialize policy: {err}"))?;
    assert!(legacy.get("ignored_build_output").is_none(), "{legacy}");
    if let Some(object) = legacy.as_object_mut() {
        object.remove("ignored_build_output");
    }
    let decoded: EditCagePolicy =
        serde_json::from_value(legacy).map_err(|err| format!("decode legacy policy: {err}"))?;
    assert_eq!(decoded.ignored_build_output, None);
    Ok(())
}

fn lockfile_policy() -> Result<EditCagePolicy, String> {
    let mut policy = policy()?;
    policy.forbidden_paths = vec![CagePathRule::subtree("src")?];
    policy.untracked_build_lockfile = Some(CagePathRule::exact("Cargo.lock")?);
    Ok(policy)
}

fn violation_paths(verdict: &EditCageVerdict) -> Vec<&str> {
    verdict
        .violations
        .iter()
        .map(|violation| violation.path.as_str())
        .collect()
}

#[test]
fn untracked_build_lockfile_is_build_state_only_while_untracked() -> Result<(), String> {
    // Cargo creates the lockfile between the phases; Git never tracks it.
    let fixture = git_fixture("untracked-lockfile-created")?;
    let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected edit: {err}"))?;
    fs::write(fixture.root.join("Cargo.lock"), "version = 4\n")
        .map_err(|err| format!("write generated lockfile: {err}"))?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );
    assert!(
        !verdict
            .changed_paths
            .iter()
            .any(|path| path == "Cargo.lock")
    );

    // Control: without the declaration the same lockfile is an edit.
    let fixture = git_fixture("untracked-lockfile-undeclared")?;
    let mut undeclared = lockfile_policy()?;
    undeclared.untracked_build_lockfile = None;
    let baseline = capture_attempt_baseline(&fixture.root, &undeclared)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected edit: {err}"))?;
    fs::write(fixture.root.join("Cargo.lock"), "version = 4\n")
        .map_err(|err| format!("write generated lockfile: {err}"))?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Violated,
        "{verdict:?}"
    );
    assert_eq!(violation_paths(&verdict), vec!["Cargo.lock"]);

    // Staging the generated lockfile makes it tracked: an edit again.
    let fixture = git_fixture("untracked-lockfile-staged")?;
    let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected edit: {err}"))?;
    fs::write(fixture.root.join("Cargo.lock"), "version = 4\n")
        .map_err(|err| format!("write generated lockfile: {err}"))?;
    git_ok(&fixture.root, &["add", "Cargo.lock"])?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Violated,
        "{verdict:?}"
    );
    assert_eq!(violation_paths(&verdict), vec!["Cargo.lock"]);

    // A lockfile tracked at the baseline stays observed when it changes.
    let fixture = git_fixture("tracked-lockfile-modified")?;
    fs::write(fixture.root.join("Cargo.lock"), "version = 4\n")
        .map_err(|err| format!("write tracked lockfile: {err}"))?;
    git_ok(&fixture.root, &["add", "Cargo.lock"])?;
    git_ok(&fixture.root, &["commit", "-qm", "track lockfile"])?;
    let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected edit: {err}"))?;
    fs::write(fixture.root.join("Cargo.lock"), "version = 4\n# updated\n")
        .map_err(|err| format!("modify tracked lockfile: {err}"))?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Violated,
        "{verdict:?}"
    );
    assert_eq!(violation_paths(&verdict), vec!["Cargo.lock"]);
    Ok(())
}

#[test]
fn later_operational_writes_leave_only_the_bound_delta() -> Result<(), String> {
    let mut policy = policy()?;
    policy
        .forbidden_paths
        .push(CagePathRule::exact("target/ripr/forbidden.json")?);
    policy
        .allowed_edit_surface
        .push(CagePathRule::exact("target/ripr/authored.json")?);
    let bound = delta_with_admitted_external_test(vec![
        AttemptPathChange::modified("tests/pricing.rs"),
        AttemptPathChange::added("target/ripr/workflow/agent-verify.json"),
    ]);
    let bound_verdict = evaluate_edit_cage(&policy, &bound);
    assert_eq!(bound_verdict.status, EditCageVerdictStatus::Compliant);
    assert_eq!(
        bound_verdict.changed_paths,
        ["target/ripr/workflow/agent-verify.json", "tests/pricing.rs"]
    );
    let project = |changes: Vec<AttemptPathChange>| {
        without_later_operational_writes(
            &policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: bound.external_test_file_region.clone(),
                changes,
            },
            &bound_verdict.changed_paths,
        )
    };

    // Output a later command wrote (a new receipt, a rewritten cache
    // entry) drops out, and the bound delta and verdict are recovered.
    let later = project(
        bound
            .changes
            .iter()
            .cloned()
            .chain([
                AttemptPathChange::added("target/ripr/reports/agent-receipt.json"),
                AttemptPathChange::modified("target/ripr/workflow/agent-status.json"),
            ])
            .collect(),
    );
    assert_eq!(later, bound);
    assert_eq!(evaluate_edit_cage(&policy, &later), bound_verdict);

    // Anything else still moves the delta: an edit outside the cage, a
    // forbidden or authored path under the operational subtree, a renamed
    // operational path, a changed kind for a bound path, a vanished bound
    // change, or an incomparable recomputation.
    for extra in [
        AttemptPathChange::added("notes.txt"),
        AttemptPathChange::modified("src/lib.rs"),
        AttemptPathChange::added("target/ripr/forbidden.json"),
        AttemptPathChange::added("target/ripr/authored.json"),
        AttemptPathChange::renamed("target/ripr/a.json", "target/ripr/b.json"),
    ] {
        let mut changes = bound.changes.clone();
        changes.push(extra.clone());
        assert_eq!(project(changes.clone()).changes, changes, "{extra:?}");
    }
    let changed_kind = vec![
        AttemptPathChange::modified("tests/pricing.rs"),
        AttemptPathChange::deleted("target/ripr/workflow/agent-verify.json"),
    ];
    assert_eq!(project(changed_kind.clone()).changes, changed_kind);
    let vanished = vec![AttemptPathChange::modified("tests/pricing.rs")];
    assert_ne!(project(vanished.clone()), bound);
    let incomparable = without_later_operational_writes(
        &policy,
        &AttemptDelta {
            comparable: false,
            inline_test_region: None,
            external_test_file_region: None,
            changes: bound.changes.clone(),
        },
        &bound_verdict.changed_paths,
    );
    assert!(!incomparable.comparable);
    Ok(())
}

#[test]
fn untracked_build_lockfile_policy_shape_is_validated_and_optional() -> Result<(), String> {
    let mut subtree = lockfile_policy()?;
    subtree.untracked_build_lockfile = Some(CagePathRule::subtree("Cargo.lock")?);
    let mut selected = lockfile_policy()?;
    selected.untracked_build_lockfile = Some(CagePathRule::exact("tests/pricing.rs")?);
    for invalid_policy in [subtree, selected] {
        let verdict = evaluate_edit_cage(
            &invalid_policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![AttemptPathChange::modified("tests/pricing.rs")],
            },
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
        assert!(
            verdict
                .violations
                .iter()
                .any(|violation| violation.kind == EditCageViolationKind::InvalidPolicy),
            "{verdict:?}"
        );
    }
    let legacy =
        serde_json::to_value(policy()?).map_err(|err| format!("serialize policy: {err}"))?;
    assert!(legacy.get("untracked_build_lockfile").is_none(), "{legacy}");
    let decoded: EditCagePolicy =
        serde_json::from_value(legacy).map_err(|err| format!("decode legacy policy: {err}"))?;
    assert_eq!(decoded.untracked_build_lockfile, None);
    Ok(())
}

#[test]
fn descendant_commits_are_evaluated_only_when_head_movement_is_admitted() -> Result<(), String> {
    // A committed focused test: incomparable under the exact-head rule,
    // compliant (with the committed path observed) when admitted.
    let fixture = git_fixture("committed-test")?;
    let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected edit: {err}"))?;
    git_ok(&fixture.root, &["commit", "-qam", "focused test"])?;
    let (exact, _) = evaluate_repository_edit_cage_with_head_movement(
        &baseline,
        HeadMovement::RequireBaselineHead,
    )?;
    assert!(!exact.comparable);
    let (delta, verdict) = evaluate_repository_edit_cage_with_head_movement(
        &baseline,
        HeadMovement::AdmitDescendantCommits,
    )?;
    assert!(delta.comparable);
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Compliant,
        "{verdict:?}"
    );
    assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);

    // A production change hidden in a commit whose worktree and index
    // were later restored to the baseline: only the commit range carries
    // it, and the cage still refuses it.
    let fixture = git_fixture("committed-production")?;
    let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
    let base_head = git_text(&fixture.root, &["rev-parse", "HEAD"])?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected edit: {err}"))?;
    fs::write(
        fixture.root.join("src/pricing.rs"),
        "pub fn price() { todo() }\n",
    )
    .map_err(|err| format!("write production edit: {err}"))?;
    git_ok(&fixture.root, &["commit", "-qam", "test and production"])?;
    git_ok(
        &fixture.root,
        &["checkout", &base_head, "--", "src/pricing.rs"],
    )?;
    let (delta, verdict) = evaluate_repository_edit_cage_with_head_movement(
        &baseline,
        HeadMovement::AdmitDescendantCommits,
    )?;
    assert!(delta.comparable);
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Violated,
        "{verdict:?}"
    );
    assert_eq!(violation_paths(&verdict), vec!["src/pricing.rs"]);

    // Rewritten history (an amend of the baseline commit) never
    // descends from the baseline head.
    let fixture = git_fixture("amended-baseline")?;
    let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected edit: {err}"))?;
    git_ok(&fixture.root, &["commit", "-qa", "--amend", "--no-edit"])?;
    let (delta, verdict) = evaluate_repository_edit_cage_with_head_movement(
        &baseline,
        HeadMovement::AdmitDescendantCommits,
    )?;
    assert!(!delta.comparable);
    assert_eq!(
        verdict.status,
        EditCageVerdictStatus::Incomparable,
        "{verdict:?}"
    );
    Ok(())
}

#[test]
fn changed_expected_output_uses_exact_identity_and_remains_compliant() -> Result<(), String> {
    let fixture = git_fixture("ignored-exact-expected-change")?;
    commit_target_ignore(&fixture)?;
    let path = fixture.root.join("target/ripr/cache.bin");
    fs::create_dir_all(
        path.parent()
            .ok_or_else(|| "missing cache parent".to_string())?,
    )
    .map_err(|err| format!("create expected cache parent: {err}"))?;
    let file = fs::File::create(&path).map_err(|err| format!("create expected cache: {err}"))?;
    // The 1 MiB mutation below sits between the five legacy sparse probe
    // offsets for this exact 16 MiB file.
    file.set_len(MAX_CAPTURE_FILE_BYTES)
        .map_err(|err| format!("size expected cache: {err}"))?;
    let original_modified = fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .map_err(|err| format!("read expected cache timestamp: {err}"))?;

    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    mutate_oversized_file(&fixture, "target/ripr/cache.bin")?;
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .map_err(|err| format!("reopen expected cache: {err}"))?;
    file.set_times(fs::FileTimes::new().set_modified(original_modified))
        .map_err(|err| format!("restore expected cache timestamp: {err}"))?;

    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
    assert_eq!(
        verdict.changed_paths,
        vec![
            "target/ripr/cache.bin".to_string(),
            "tests/pricing.rs".to_string()
        ]
    );
    Ok(())
}

#[test]
fn oversized_expected_output_is_incomparable_without_exact_identity() -> Result<(), String> {
    let fixture = git_fixture("ignored-oversized-expected-incomparable")?;
    commit_target_ignore(&fixture)?;
    create_oversized_ignored_file(&fixture, "target/ripr/cache.bin")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    assert_eq!(
        evaluate_repository_edit_cage(&baseline)?.status,
        EditCageVerdictStatus::Incomparable
    );
    Ok(())
}

#[test]
fn expected_write_hardlink_escape_is_incomparable() -> Result<(), String> {
    let fixture = git_fixture("expected-hardlink-escape")?;
    let external = external_fixture("expected-hardlink-escape")?;
    commit_target_ignore(&fixture)?;
    let external_file = external.root.join("outside.bin");
    fs::write(&external_file, "outside-before\n")
        .map_err(|err| format!("write external hardlink target: {err}"))?;
    let link = fixture.root.join("target/ripr/cache.bin");
    fs::create_dir_all(
        link.parent()
            .ok_or_else(|| "missing cache parent".to_string())?,
    )
    .map_err(|err| format!("create expected cache parent: {err}"))?;
    fs::hard_link(&external_file, &link)
        .map_err(|err| format!("create escaping hardlink: {err}"))?;

    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    fs::write(&link, "outside-after\n")
        .map_err(|err| format!("write through escaping hardlink: {err}"))?;
    assert_eq!(
        evaluate_repository_edit_cage(&baseline)?.status,
        EditCageVerdictStatus::Incomparable
    );
    assert_eq!(
        fs::read_to_string(&external_file)
            .map_err(|err| format!("read external hardlink target: {err}"))?,
        "outside-after\n"
    );
    Ok(())
}

/// Retained repair-attempt artifacts accumulate (about 9 MB per attempt on
/// a ~1000-seam repository). Their total size must not spend the exact
/// content budget and make every later baseline ambiguous.
#[test]
fn retained_attempt_store_larger_than_the_capture_budget_is_not_ambiguous() -> Result<(), String> {
    let fixture = git_fixture("retained-attempt-store-budget")?;
    commit_target_ignore(&fixture)?;
    let store = fixture
        .root
        .join("target/ripr/repair-attempts/repair-attempt-old/artifacts");
    fs::create_dir_all(&store).map_err(|err| format!("create attempt store: {err}"))?;
    let chunk = vec![b'x'; (MAX_CAPTURE_FILE_BYTES / 2) as usize];
    let files = (MAX_CAPTURE_TOTAL_FILE_BYTES / chunk.len() as u64) + 2;
    for index in 0..files {
        fs::write(store.join(format!("before.{index}.json")), &chunk)
            .map_err(|err| format!("write retained artifact: {err}"))?;
    }
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    assert!(
        !baseline.is_ambiguous(),
        "retained attempt artifacts beyond the exact-capture budget must not make the baseline ambiguous"
    );
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    assert_eq!(
        evaluate_repository_edit_cage(&baseline)?.status,
        EditCageVerdictStatus::Compliant
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn staged_publication_pair_left_by_an_interrupted_writer_is_not_ambiguous() -> Result<(), String> {
    let fixture = git_fixture("staged-publication-pair")?;
    commit_target_ignore(&fixture)?;
    let dir = fixture
        .root
        .join("target/ripr/repair-attempts/attempt-1/artifacts");
    fs::create_dir_all(&dir).map_err(|err| format!("create artifacts dir: {err}"))?;
    let destination = dir.join("after.check-findings.json");
    fs::write(&destination, "{}\n").map_err(|err| format!("write destination: {err}"))?;
    fs::hard_link(&destination, dir.join("after.check-findings.tmp-441-3"))
        .map_err(|err| format!("link staging name: {err}"))?;

    assert!(writable_path_components_are_safe(
        &fixture.root,
        "target/ripr/repair-attempts/attempt-1/artifacts/after.check-findings.json"
    )?);
    assert!(writable_path_components_are_safe(
        &fixture.root,
        "target/ripr/repair-attempts/attempt-1/artifacts/after.check-findings.tmp-441-3"
    )?);
    Ok(())
}

/// The pair rule is limited to the attempt store (#12847): the same
/// destination-plus-staging-name shape elsewhere is an unaccounted second
/// name for the file and stays refused.
#[cfg(unix)]
#[test]
fn staged_publication_pair_outside_the_attempt_store_stays_unsafe() -> Result<(), String> {
    let fixture = git_fixture("staged-pair-outside-store")?;
    commit_target_ignore(&fixture)?;
    // The sibling spellings share the store's name as a prefix without the
    // trailing separator (#13553): they are not the store.
    for dir_relative in [
        "src",
        "target/ripr/artifacts",
        "target/ripr/workflow",
        "target/ripr/repair-attempts-old",
        "target/ripr/repair-attempts-old/attempt-1/artifacts",
    ] {
        let dir = fixture.root.join(dir_relative);
        fs::create_dir_all(&dir).map_err(|err| format!("create {dir_relative}: {err}"))?;
        let destination = dir.join("lib.rs");
        fs::write(&destination, "{}\n").map_err(|err| format!("write {dir_relative}: {err}"))?;
        fs::hard_link(&destination, dir.join("lib.tmp-1-1"))
            .map_err(|err| format!("link staging name in {dir_relative}: {err}"))?;
        assert!(
            !writable_path_components_are_safe(&fixture.root, &format!("{dir_relative}/lib.rs"))?,
            "{dir_relative}: a staged pair outside the attempt store must stay unsafe"
        );
    }
    // The same shape inside the attempt store is still accepted.
    let store = fixture
        .root
        .join("target/ripr/repair-attempts/attempt-1/artifacts");
    fs::create_dir_all(&store).map_err(|err| format!("create store: {err}"))?;
    let destination = store.join("lib.rs");
    fs::write(&destination, "{}\n").map_err(|err| format!("write store file: {err}"))?;
    fs::hard_link(&destination, store.join("lib.tmp-1-1"))
        .map_err(|err| format!("link store staging name: {err}"))?;
    assert!(writable_path_components_are_safe(
        &fixture.root,
        "target/ripr/repair-attempts/attempt-1/artifacts/lib.rs"
    )?);
    Ok(())
}

/// A plain file spelled exactly like the store directory is not the store
/// (#13553): the prefix carries its trailing separator, so a staging-shaped
/// twin of that file stays refused.
#[cfg(unix)]
#[test]
fn staged_pair_on_a_file_named_like_the_attempt_store_stays_unsafe() -> Result<(), String> {
    let fixture = git_fixture("staged-pair-store-named-file")?;
    commit_target_ignore(&fixture)?;
    let parent = fixture.root.join("target/ripr");
    fs::create_dir_all(&parent).map_err(|err| format!("create target/ripr: {err}"))?;
    let file = parent.join("repair-attempts");
    fs::write(&file, "{}\n").map_err(|err| format!("write store-named file: {err}"))?;
    fs::hard_link(&file, parent.join("repair-attempts.tmp-1-1"))
        .map_err(|err| format!("link staging name: {err}"))?;
    assert!(
        !writable_path_components_are_safe(&fixture.root, "target/ripr/repair-attempts")?,
        "a file named like the store must not borrow the store's pair exemption"
    );
    Ok(())
}

/// An explicit store outside `target/ripr` accepts the same interrupted
/// pair, bound to its own `<store>/<attempt>` subtree and nothing else
/// (#13553).
#[cfg(unix)]
#[test]
fn explicit_store_staged_pair_is_scoped_to_its_attempt_subtree() -> Result<(), String> {
    let fixture = git_fixture("staged-pair-explicit-store")?;
    commit_target_ignore(&fixture)?;
    let mut policy = policy()?;
    policy.expected_operational_writes = vec![
        CagePathRule::subtree("target/ripr")?,
        CagePathRule::subtree("stores/one/attempt-1")?,
        CagePathRule::exact("notes/exact.rs")?,
    ];
    let scopes = explicit_store_pair_scopes(&policy);
    assert_eq!(
        scopes.iter().map(|rule| rule.path()).collect::<Vec<_>>(),
        vec!["stores/one/attempt-1"],
        "only the subtree outside target/ripr is the explicit store"
    );
    for (dir_relative, safe) in [
        ("stores/one/attempt-1/artifacts", true),
        ("stores/one/attempt-10/artifacts", false),
        ("stores/one/attempt-1-old", false),
        ("stores/two/attempt-1/artifacts", false),
        ("notes", false),
    ] {
        let dir = fixture.root.join(dir_relative);
        fs::create_dir_all(&dir).map_err(|err| format!("create {dir_relative}: {err}"))?;
        let file_name = if dir_relative == "notes" {
            "exact.rs"
        } else {
            "lib.rs"
        };
        let destination = dir.join(file_name);
        fs::write(&destination, "{}\n").map_err(|err| format!("write {dir_relative}: {err}"))?;
        let staging = dir.join(format!("{}.tmp-1-1", file_name.trim_end_matches(".rs")));
        fs::hard_link(&destination, &staging)
            .map_err(|err| format!("link staging name in {dir_relative}: {err}"))?;
        assert_eq!(
            writable_path_components_are_safe_in(
                &fixture.root,
                &format!("{dir_relative}/{file_name}"),
                &scopes
            )?,
            safe,
            "{dir_relative}: staged pair acceptance"
        );
        // Without the explicit-store scope no spelling outside the default
        // store is accepted.
        assert!(
            !writable_path_components_are_safe(
                &fixture.root,
                &format!("{dir_relative}/{file_name}")
            )?,
            "{dir_relative}: default policy must keep refusing"
        );
    }
    Ok(())
}

/// The capture path carries the explicit store's scope into the pair rule
/// (#13553): an interrupted pair in the store leaves the baseline
/// comparable, while the same pair elsewhere under an operational write
/// still marks it ambiguous.
#[cfg(unix)]
#[test]
fn capture_accepts_an_explicit_store_pair_and_still_flags_other_pairs() -> Result<(), String> {
    let mut outcomes = Vec::new();
    for dir_relative in ["stores/one/attempt-1/artifacts", "target/ripr/artifacts"] {
        let fixture = git_fixture("capture-explicit-store-pair")?;
        commit_target_ignore(&fixture)?;
        let dir = fixture.root.join(dir_relative);
        fs::create_dir_all(&dir).map_err(|err| format!("create {dir_relative}: {err}"))?;
        let destination = dir.join("lib.rs");
        fs::write(&destination, "{}\n").map_err(|err| format!("write {dir_relative}: {err}"))?;
        fs::hard_link(&destination, dir.join("lib.tmp-1-1"))
            .map_err(|err| format!("link staging name in {dir_relative}: {err}"))?;
        let mut policy = policy()?;
        policy
            .expected_operational_writes
            .push(CagePathRule::subtree("stores/one/attempt-1")?);
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        // The after phase re-captures through the same inventory path.
        let after = reevaluation_capture(&baseline)?;
        outcomes.push((dir_relative, baseline.is_ambiguous(), after.is_ambiguous()));
    }
    assert_eq!(
        outcomes,
        vec![
            ("stores/one/attempt-1/artifacts", false, false),
            ("target/ripr/artifacts", true, true)
        ],
        "the explicit store's pair is comparable; a pair outside any store is ambiguous"
    );
    Ok(())
}

/// A live publisher removes its staging name between the caller's `nlink`
/// read and the directory listing (#12848). The stale two-link metadata
/// must resolve to the single remaining link, not a transient refusal; a
/// destination that still has a second link elsewhere stays refused.
#[cfg(unix)]
#[test]
fn staging_name_removed_after_the_nlink_read_is_not_ambiguous() -> Result<(), String> {
    use std::os::unix::fs::MetadataExt as _;
    let fixture = git_fixture("staged-pair-live-writer")?;
    let external = external_fixture("staged-pair-live-writer")?;
    commit_target_ignore(&fixture)?;
    let dir = fixture
        .root
        .join("target/ripr/repair-attempts/attempt-1/artifacts");
    fs::create_dir_all(&dir).map_err(|err| format!("create store: {err}"))?;
    let destination = dir.join("after.json");
    fs::write(&destination, "{}\n").map_err(|err| format!("write destination: {err}"))?;
    let staging = dir.join("after.tmp-7-1");
    fs::hard_link(&destination, &staging).map_err(|err| format!("link staging: {err}"))?;
    let stale = fs::symlink_metadata(&destination).map_err(|err| format!("stat: {err}"))?;
    assert_eq!(stale.nlink(), 2, "fixture must read two links first");

    fs::remove_file(&staging).map_err(|err| format!("publisher unlink: {err}"))?;
    assert!(
        links_are_staged_publication_pair(&destination, &stale)?,
        "a pair that completed after the nlink read is one safe link"
    );

    // A second link outside the directory is not a completed publication.
    let outside = external.root.join("outside.json");
    fs::hard_link(&destination, &outside).map_err(|err| format!("link outside: {err}"))?;
    assert!(
        !links_are_staged_publication_pair(&destination, &stale)?,
        "an external second link must stay refused"
    );
    Ok(())
}

#[test]
fn staged_publication_residue_is_detected_by_name_on_every_platform() -> Result<(), String> {
    assert!(is_staging_name("after.check-findings.tmp-441-3"));
    assert!(!is_staging_name("notes.tmp-x-1"));
    assert!(!is_staging_name("after.check-findings.json"));
    let fixture = git_fixture("staged-residue-by-name")?;
    let dir = fixture.root.join("artifacts");
    fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    fs::write(dir.join("after.check-findings.json"), "{}\n")
        .map_err(|err| format!("write destination: {err}"))?;
    assert!(!directory_has_staged_publication_residue(&dir));
    fs::write(dir.join("after.check-findings.tmp-441-3"), "{}\n")
        .map_err(|err| format!("write staging: {err}"))?;
    assert!(directory_has_staged_publication_residue(&dir));
    assert_eq!(
        staged_publication_residue_names(&dir),
        vec!["after.check-findings.tmp-441-3".to_string()]
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn staged_publication_residue_is_reported_for_currentness() -> Result<(), String> {
    let fixture = git_fixture("staged-publication-residue")?;
    let dir = fixture
        .root
        .join("target/ripr/repair-attempts/attempt-1/artifacts");
    assert!(!directory_has_staged_publication_residue(&dir));
    fs::create_dir_all(&dir).map_err(|err| format!("create artifacts dir: {err}"))?;
    let destination = dir.join("after.check-findings.json");
    fs::write(&destination, "{}\n").map_err(|err| format!("write destination: {err}"))?;
    assert!(!directory_has_staged_publication_residue(&dir));
    fs::write(dir.join("notes.tmp-x-1"), "{}\n").map_err(|err| format!("write: {err}"))?;
    assert!(!directory_has_staged_publication_residue(&dir));
    fs::hard_link(&destination, dir.join("after.check-findings.tmp-441-3"))
        .map_err(|err| format!("link staging name: {err}"))?;
    assert!(directory_has_staged_publication_residue(&dir));
    assert_eq!(
        staged_publication_residue_names(&dir),
        vec!["after.check-findings.tmp-441-3".to_string()]
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn hard_links_that_are_not_a_staged_publication_pair_stay_unsafe() -> Result<(), String> {
    let fixture = git_fixture("unstaged-hardlinks")?;
    let external = external_fixture("unstaged-hardlinks")?;
    commit_target_ignore(&fixture)?;
    let dir = fixture
        .root
        .join("target/ripr/repair-attempts/attempt-1/artifacts");
    fs::create_dir_all(&dir).map_err(|err| format!("create artifacts dir: {err}"))?;
    let destination = dir.join("after.check-findings.json");
    fs::write(&destination, "{}\n").map_err(|err| format!("write destination: {err}"))?;

    // A staging-shaped name for another stem, a non-numeric suffix, a third
    // link, and a link outside the directory each keep the path unsafe.
    for (label, extra) in [
        ("other stem", dir.join("receipt.tmp-1-1")),
        ("non-numeric", dir.join("after.check-findings.tmp-x-1")),
        ("plain alias", dir.join("alias.json")),
        ("external", external.root.join("outside.json")),
    ] {
        fs::hard_link(&destination, &extra).map_err(|err| format!("link {label}: {err}"))?;
        assert!(
            !writable_path_components_are_safe(
                &fixture.root,
                "target/ripr/repair-attempts/attempt-1/artifacts/after.check-findings.json"
            )?,
            "{label} link must stay unsafe"
        );
        fs::remove_file(&extra).map_err(|err| format!("unlink {label}: {err}"))?;
    }
    fs::hard_link(&destination, dir.join("after.check-findings.tmp-1-1"))
        .map_err(|err| format!("link first staging name: {err}"))?;
    fs::hard_link(&destination, dir.join("after.check-findings.tmp-2-1"))
        .map_err(|err| format!("link second staging name: {err}"))?;
    assert!(
        !writable_path_components_are_safe(
            &fixture.root,
            "target/ripr/repair-attempts/attempt-1/artifacts/after.check-findings.json"
        )?,
        "a third link must stay unsafe"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn unchanged_expected_write_symlink_escape_is_incomparable() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let fixture = git_fixture("expected-symlink-escape")?;
    let external = external_fixture("expected-symlink-escape")?;
    commit_target_ignore(&fixture)?;
    let external_file = external.root.join("outside.bin");
    fs::write(&external_file, "outside-before\n")
        .map_err(|err| format!("write external symlink target: {err}"))?;
    let link = fixture.root.join("target/ripr/escape");
    fs::create_dir_all(
        link.parent()
            .ok_or_else(|| "missing link parent".to_string())?,
    )
    .map_err(|err| format!("create expected link parent: {err}"))?;
    symlink(&external.root, &link)
        .map_err(|err| format!("create escaping expected symlink: {err}"))?;

    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    fs::write(link.join("outside.bin"), "outside-after\n")
        .map_err(|err| format!("write through escaping symlink: {err}"))?;
    assert_eq!(
        evaluate_repository_edit_cage(&baseline)?.status,
        EditCageVerdictStatus::Incomparable
    );
    assert_eq!(
        fs::read_to_string(&external_file)
            .map_err(|err| format!("read external symlink target: {err}"))?,
        "outside-after\n"
    );
    Ok(())
}

#[test]
fn unbounded_repository_content_cannot_earn_compliance() -> Result<(), String> {
    let fixture = git_fixture("unbounded-content")?;
    let oversized = fixture.root.join("oversized.bin");
    let file =
        fs::File::create(&oversized).map_err(|err| format!("create oversized fixture: {err}"))?;
    file.set_len(MAX_CAPTURE_FILE_BYTES + 1)
        .map_err(|err| format!("size oversized fixture: {err}"))?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;

    assert_eq!(
        evaluate_repository_edit_cage(&baseline)?.status,
        EditCageVerdictStatus::Incomparable
    );
    Ok(())
}

#[test]
fn aggregate_file_budget_fails_closed_before_reading() -> Result<(), String> {
    let fixture = git_fixture("aggregate-budget")?;
    let mut remaining = 1;
    let mut remaining_work = MAX_CAPTURE_TOTAL_WORK_BYTES;
    let identity = worktree_identity(
        &fixture.root,
        "tests/pricing.rs",
        &mut remaining,
        &mut remaining_work,
        false,
        false,
    )?;
    if identity != WorktreeIdentity::Other {
        return Err(format!(
            "file larger than remaining aggregate budget was accepted: {identity:?}"
        ));
    }
    if remaining != 1 {
        return Err("rejected file consumed aggregate budget".to_string());
    }
    Ok(())
}

#[test]
fn aggregate_file_budget_restarts_for_the_stability_pass() -> Result<(), String> {
    let fixture = git_fixture("aggregate-budget-stability")?;
    fs::create_dir_all(fixture.root.join("bulk"))
        .map_err(|err| format!("create aggregate fixture directory: {err}"))?;
    for index in 0..3 {
        let path = fixture.root.join(format!("bulk/{index}.bin"));
        let file = fs::File::create(&path)
            .map_err(|err| format!("create aggregate fixture {}: {err}", path.display()))?;
        file.set_len(11 * 1024 * 1024)
            .map_err(|err| format!("size aggregate fixture {}: {err}", path.display()))?;
    }
    git_ok(&fixture.root, &["add", "bulk"])?;
    git_ok(
        &fixture.root,
        &["commit", "-qm", "add bounded tracked content"],
    )?;

    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;

    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
    assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
    Ok(())
}

#[test]
fn repository_delta_retains_every_forbidden_attempt_edit() -> Result<(), String> {
    let fixture = git_fixture("forbidden")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write selected test: {err}"))?;
    fs::write(fixture.root.join("src/pricing.rs"), "pub fn changed() {}\n")
        .map_err(|err| format!("write production edit: {err}"))?;
    fs::write(fixture.root.join("Cargo.toml"), "[workspace]\nmembers=[]\n")
        .map_err(|err| format!("write config edit: {err}"))?;

    let verdict = evaluate_repository_edit_cage(&baseline)?;
    assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
    assert_eq!(
        verdict.changed_paths,
        vec![
            "Cargo.toml".to_string(),
            "src/pricing.rs".to_string(),
            "tests/pricing.rs".to_string()
        ]
    );
    assert_eq!(
        verdict
            .violations
            .iter()
            .filter(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
            .count(),
        2
    );
    Ok(())
}

#[test]
fn repository_delta_fails_closed_for_head_rename_case_and_symlink_ambiguity() -> Result<(), String>
{
    let head = git_fixture("head-movement")?;
    let head_baseline = capture_attempt_baseline(&head.root, &policy()?)?;
    fs::write(head.root.join("tests/pricing.rs"), "fn concurrent() {}\n")
        .map_err(|err| format!("write concurrent commit: {err}"))?;
    git_ok(&head.root, &["add", "tests/pricing.rs"])?;
    git_ok(&head.root, &["commit", "-qm", "concurrent head movement"])?;
    assert_eq!(
        evaluate_repository_edit_cage(&head_baseline)?.status,
        EditCageVerdictStatus::Incomparable
    );

    let renamed = git_fixture("rename")?;
    let rename_baseline = capture_attempt_baseline(&renamed.root, &policy()?)?;
    git_ok(
        &renamed.root,
        &["mv", "tests/pricing.rs", "tests/pricing_new.rs"],
    )?;
    assert_ne!(
        evaluate_repository_edit_cage(&rename_baseline)?.status,
        EditCageVerdictStatus::Compliant
    );

    let case = git_fixture("case-collision")?;
    let oid = git_text(&case.root, &["rev-parse", "HEAD:tests/pricing.rs"])?;
    git_ok(
        &case.root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{oid},tests/Case.rs"),
        ],
    )?;
    git_ok(
        &case.root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{oid},tests/case.rs"),
        ],
    )?;
    let case_baseline = capture_attempt_baseline(&case.root, &policy()?)?;
    fs::write(case.root.join("tests/pricing.rs"), "fn changed() {}\n")
        .map_err(|err| format!("write case fixture selected test: {err}"))?;
    assert_eq!(
        evaluate_repository_edit_cage(&case_baseline)?.status,
        EditCageVerdictStatus::Incomparable
    );

    let symlink = git_fixture("symlink")?;
    let symlink_baseline = capture_attempt_baseline(&symlink.root, &policy()?)?;
    fs::write(symlink.root.join("link-target.txt"), "../outside.rs\n")
        .map_err(|err| format!("write symlink blob source: {err}"))?;
    let link_oid = git_text(&symlink.root, &["hash-object", "-w", "link-target.txt"])?;
    git_ok(
        &symlink.root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{link_oid},tests/pricing.rs"),
        ],
    )?;
    assert_eq!(
        evaluate_repository_edit_cage(&symlink_baseline)?.status,
        EditCageVerdictStatus::Incomparable
    );
    Ok(())
}

#[test]
fn inventory_flags_non_ascii_case_pairs_as_ambiguous() {
    let (_, ambiguous) = inventory_paths(
        "\u{c9}.rs\0\u{e9}.rs\0".as_bytes(),
        b"",
        b"",
        10,
        |_: &str, _: bool| false,
    )
    .unwrap_or_default();
    assert!(ambiguous);
    let (_, distinct) = inventory_paths(
        "\u{e9}.rs\0e.rs\0".as_bytes(),
        b"",
        b"",
        10,
        |_: &str, _: bool| false,
    )
    .unwrap_or_default();
    assert!(!distinct);
}

#[test]
fn nonzero_or_duplicate_index_stages_are_explicitly_ambiguous() -> Result<(), String> {
    let oid = "0".repeat(40);
    let nonzero = format!("100644 {oid} 2\ttests/pricing.rs\0");
    let mut paths = BTreeMap::new();
    let mut ambiguous = false;
    apply_index_records(&mut paths, &mut ambiguous, nonzero.as_bytes())?;
    if !ambiguous {
        return Err("nonzero index stage was accepted as comparable".to_string());
    }

    let duplicate = format!("100644 {oid} 0\ttests/pricing.rs\0100644 {oid} 0\ttests/pricing.rs\0");
    paths.clear();
    ambiguous = false;
    apply_index_records(&mut paths, &mut ambiguous, duplicate.as_bytes())?;
    if !ambiguous {
        return Err("duplicate index path was accepted as comparable".to_string());
    }
    Ok(())
}

#[test]
fn real_merge_conflict_index_cannot_earn_compliance() -> Result<(), String> {
    let fixture = git_fixture("index-conflict")?;
    git_ok(&fixture.root, &["checkout", "-qb", "other"])?;
    fs::write(fixture.root.join("tests/pricing.rs"), "fn other() {}\n")
        .map_err(|err| format!("write other branch: {err}"))?;
    git_ok(&fixture.root, &["commit", "-qam", "other branch"])?;
    git_ok(&fixture.root, &["checkout", "-q", "-"])?;
    fs::write(fixture.root.join("tests/pricing.rs"), "fn primary() {}\n")
        .map_err(|err| format!("write primary branch: {err}"))?;
    git_ok(&fixture.root, &["commit", "-qam", "primary branch"])?;
    let merge_result = git_bytes(&fixture.root, &["merge", "other"]);
    if merge_result.is_ok() {
        return Err("fixture merge unexpectedly avoided a conflict".to_string());
    }
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    if !baseline.ambiguous {
        return Err("real unmerged index was accepted as comparable".to_string());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn no_follow_open_rejects_replacement_symlink_before_reading() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let fixture = git_fixture("no-follow-symlink")?;
    let path = fixture.root.join("replacement");
    symlink("tests/pricing.rs", &path)
        .map_err(|err| format!("create replacement symlink: {err}"))?;
    if open_regular_file_no_follow(&path).is_ok() {
        return Err("no-follow adapter opened a replacement symlink".to_string());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn nonblocking_open_rejects_fifo_without_waiting_for_a_writer() -> Result<(), String> {
    let fixture = git_fixture("nonblocking-fifo")?;
    git_ok(
        &fixture.root,
        &[
            "-c",
            "alias.make-fifo=!mkfifo",
            "make-fifo",
            "replacement-fifo",
        ],
    )?;
    let started = std::time::Instant::now();
    let file = open_regular_file_no_follow(&fixture.root.join("replacement-fifo"))
        .map_err(|err| format!("nonblocking FIFO open failed unexpectedly: {err}"))?;
    let metadata = file
        .metadata()
        .map_err(|err| format!("inspect opened FIFO: {err}"))?;
    if metadata.is_file() {
        return Err("opened FIFO was misclassified as a regular file".to_string());
    }
    if started.elapsed() >= Duration::from_secs(2) {
        return Err("FIFO adapter open blocked waiting for a writer".to_string());
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn winsafe_authority_denies_rename_until_guard_drops_in_unicode_root() -> Result<(), String> {
    let fixture = git_fixture("winsafe authority café")?;
    let source = fixture.root.join("tests/pricing.rs");
    let destination = fixture.root.join("tests/renamed.rs");
    let guard = writable_regular_file_authority(&source)?
        .ok_or_else(|| "existing writable file had no winsafe authority".to_string())?;
    if fs::rename(&source, &destination).is_ok() {
        return Err("winsafe authority allowed pathname replacement".to_string());
    }
    drop(guard);
    fs::rename(&source, &destination)
        .map_err(|err| format!("rename after winsafe guard drop: {err}"))?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn winsafe_authority_refuses_hard_link() -> Result<(), String> {
    let fixture = git_fixture("winsafe-hardlink")?;
    let source = fixture.root.join("tests/pricing.rs");
    let link = fixture.root.join("tests/pricing-link.rs");
    fs::hard_link(&source, &link).map_err(|err| format!("create writable hard link: {err}"))?;
    match writable_regular_file_authority(&source) {
        Err(error) if error.contains("has 2 hard links") => Ok(()),
        Err(error) => Err(format!("unexpected winsafe authority error: {error}")),
        Ok(_) => Err("winsafe authority accepted a multiply linked file".to_string()),
    }
}

#[cfg(windows)]
#[test]
fn capture_handle_denies_windows_rename_until_closed() -> Result<(), String> {
    let fixture = git_fixture("deny-replacement-share")?;
    let source = fixture.root.join("tests/pricing.rs");
    let destination = fixture.root.join("tests/renamed.rs");
    let handle = open_regular_file_no_follow(&source)
        .map_err(|err| format!("open capture handle: {err}"))?;
    if fs::rename(&source, &destination).is_ok() {
        return Err("Windows capture handle allowed pathname replacement".to_string());
    }
    drop(handle);
    fs::rename(&source, &destination)
        .map_err(|err| format!("rename should succeed after capture closes: {err}"))?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn unstaged_tracked_symlink_target_change_cannot_hide_beside_allowed_edit() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let fixture = git_fixture("symlink-target-change")?;
    let link = fixture.root.join("tests/tracked-link");
    symlink("pricing.rs", &link).map_err(|err| format!("create tracked symlink fixture: {err}"))?;
    git_ok(&fixture.root, &["add", "tests/tracked-link"])?;
    git_ok(&fixture.root, &["commit", "-qm", "track symlink"])?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;

    fs::remove_file(&link).map_err(|err| format!("remove baseline symlink: {err}"))?;
    symlink("../Cargo.toml", &link).map_err(|err| format!("retarget tracked symlink: {err}"))?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write simultaneous selected edit: {err}"))?;

    let after = super::reevaluation_capture(&baseline)?;
    let before_link = baseline
        .paths
        .get("tests/tracked-link")
        .ok_or_else(|| "baseline omitted tracked symlink".to_string())?;
    let after_link = after
        .paths
        .get("tests/tracked-link")
        .ok_or_else(|| "after-state omitted tracked symlink".to_string())?;
    if before_link.worktree_identity == after_link.worktree_identity {
        return Err("distinct worktree symlink targets collapsed to one identity".to_string());
    }
    let verdict = evaluate_edit_cage(
        &baseline.policy,
        &delta_from_repository_states_with_overrides(
            &baseline,
            &after,
            Some(&[]),
            &BTreeMap::new(),
        ),
    );
    if verdict.status != EditCageVerdictStatus::Incomparable {
        return Err(format!(
            "retargeted tracked symlink plus an allowed edit must fail closed, got {:?}",
            verdict.status
        ));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn forbidden_chmod_cannot_hide_beside_allowed_edit() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = git_fixture("forbidden-chmod")?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    let production = fixture.root.join("src/pricing.rs");
    let mut permissions = fs::metadata(&production)
        .map_err(|err| format!("inspect production permissions: {err}"))?
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&production, permissions)
        .map_err(|err| format!("chmod production fixture: {err}"))?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write simultaneous selected edit: {err}"))?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    if verdict.status != EditCageVerdictStatus::Violated {
        return Err(format!(
            "forbidden chmod plus allowed edit must violate, got {:?}",
            verdict.status
        ));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn distinct_non_utf8_symlink_targets_remain_distinct() -> Result<(), String> {
    use std::os::unix::ffi::OsStringExt as _;
    use std::os::unix::fs::symlink;

    let fixture = git_fixture("non-utf8-symlink")?;
    let link = fixture.root.join("tests/tracked-link");
    symlink(std::ffi::OsString::from_vec(vec![b'a', 0x80]), &link)
        .map_err(|err| format!("create first non-UTF8 symlink: {err}"))?;
    git_ok(&fixture.root, &["add", "tests/tracked-link"])?;
    git_ok(&fixture.root, &["commit", "-qm", "track non-UTF8 symlink"])?;
    let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
    fs::remove_file(&link).map_err(|err| format!("remove first symlink: {err}"))?;
    symlink(std::ffi::OsString::from_vec(vec![b'a', 0x81]), &link)
        .map_err(|err| format!("create second non-UTF8 symlink: {err}"))?;
    fs::write(
        fixture.root.join("tests/pricing.rs"),
        SELECTED_TEST_COMPLIANT_EDIT,
    )
    .map_err(|err| format!("write simultaneous selected edit: {err}"))?;
    let verdict = evaluate_repository_edit_cage(&baseline)?;
    if verdict.status != EditCageVerdictStatus::Incomparable {
        return Err(format!(
            "distinct non-UTF8 symlink target must fail closed, got {:?}",
            verdict.status
        ));
    }
    Ok(())
}

#[test]
fn selected_test_plus_expected_receipt_write_is_compliant() -> Result<(), String> {
    let verdict = evaluate_edit_cage(
        &policy()?,
        &delta_with_admitted_external_test(vec![
            AttemptPathChange::modified("./tests/pricing.rs"),
            AttemptPathChange::added("target/ripr/reports/agent-receipt.json"),
        ]),
    );
    assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
    assert!(verdict.violations.is_empty());
    assert_eq!(
        verdict.changed_paths,
        vec![
            "target/ripr/reports/agent-receipt.json".to_string(),
            "tests/pricing.rs".to_string()
        ]
    );
    Ok(())
}

#[test]
fn forbidden_production_edit_wins_over_other_rules() -> Result<(), String> {
    let verdict = evaluate_edit_cage(
        &policy()?,
        &AttemptDelta {
            comparable: true,
            inline_test_region: None,
            external_test_file_region: None,
            changes: vec![
                AttemptPathChange::modified("tests/pricing.rs"),
                AttemptPathChange::modified("src/pricing.rs"),
            ],
        },
    );
    assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
    assert!(verdict.violations.iter().any(|violation| {
        violation.kind == EditCageViolationKind::ForbiddenPath && violation.path == "src/pricing.rs"
    }));
    Ok(())
}

#[test]
fn operational_write_does_not_substitute_for_the_selected_test() -> Result<(), String> {
    let verdict = evaluate_edit_cage(
        &policy()?,
        &AttemptDelta {
            comparable: true,
            inline_test_region: None,
            external_test_file_region: None,
            changes: vec![AttemptPathChange::added(
                "target/ripr/reports/agent-receipt.json",
            )],
        },
    );
    assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
    assert!(
        verdict
            .violations
            .iter()
            .any(|violation| { violation.kind == EditCageViolationKind::SelectedTargetNotChanged })
    );
    Ok(())
}

#[test]
fn selected_target_delete_or_rename_is_not_a_compliant_repair() -> Result<(), String> {
    for change in [
        AttemptPathChange::deleted("tests/pricing.rs"),
        AttemptPathChange::renamed("tests/pricing.rs", "tests/pricing_new.rs"),
    ] {
        let verdict = evaluate_edit_cage(
            &policy()?,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![change],
            },
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
        assert!(verdict.violations.iter().any(|violation| {
            violation.kind == EditCageViolationKind::UnexpectedDeletionOrRename
        }));
    }
    Ok(())
}

#[test]
fn rename_into_selected_target_cannot_substitute_without_baseline_authority() -> Result<(), String>
{
    let mut rename_policy = policy()?;
    rename_policy.allowed_edit_surface = vec![CagePathRule::subtree("tests")?];
    let verdict = evaluate_edit_cage(
        &rename_policy,
        &AttemptDelta {
            comparable: true,
            inline_test_region: None,
            external_test_file_region: None,
            changes: vec![AttemptPathChange::renamed(
                "tests/other.rs",
                "tests/pricing.rs",
            )],
        },
    );

    assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
    assert_eq!(
        verdict.changed_paths,
        vec!["tests/other.rs".to_string(), "tests/pricing.rs".to_string()]
    );
    assert!(
        verdict
            .violations
            .iter()
            .any(|violation| { violation.kind == EditCageViolationKind::SelectedTargetNotChanged })
    );
    assert!(!verdict.violations.iter().any(|violation| {
        violation.kind == EditCageViolationKind::UnexpectedDeletionOrRename
            && violation.path == "tests/pricing.rs"
    }));
    Ok(())
}

#[test]
fn subtree_selected_target_is_rejected_as_an_inexact_policy() -> Result<(), String> {
    let subtree_policy = EditCagePolicy {
        selected_target: CagePathRule::subtree("tests/pricing")?,
        allowed_edit_surface: vec![CagePathRule::subtree("tests/pricing")?],
        forbidden_paths: Vec::new(),
        expected_operational_writes: Vec::new(),
        ignored_build_output: None,
        untracked_build_lockfile: None,
        inline_test_module_target: false,
        external_test_file_target: false,
        declared_cargo_test_target: false,
        new_test_proposal: None,
    };
    let verdict = evaluate_edit_cage(
        &subtree_policy,
        &AttemptDelta {
            comparable: true,
            inline_test_region: None,
            external_test_file_region: None,
            changes: vec![AttemptPathChange::modified("tests/pricing/boundary.rs")],
        },
    );

    assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
    assert_eq!(
        verdict.changed_paths,
        vec!["tests/pricing/boundary.rs".to_string()]
    );
    assert!(verdict.violations.iter().any(|violation| {
        violation.kind == EditCageViolationKind::InvalidPolicy
            && violation.reason.contains("one exact")
    }));
    Ok(())
}

#[test]
fn selected_target_must_be_authored_and_disjoint_from_other_roles() -> Result<(), String> {
    let mut outside_authored_surface = policy()?;
    outside_authored_surface.allowed_edit_surface = vec![CagePathRule::exact("tests/other.rs")?];

    let mut operational_target = policy()?;
    operational_target.expected_operational_writes = vec![CagePathRule::exact("tests/pricing.rs")?];

    let mut forbidden_target = policy()?;
    forbidden_target
        .forbidden_paths
        .push(CagePathRule::exact("tests/pricing.rs")?);

    for invalid_policy in [
        outside_authored_surface,
        operational_target,
        forbidden_target,
    ] {
        let verdict = evaluate_edit_cage(
            &invalid_policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![AttemptPathChange::modified("tests/pricing.rs")],
            },
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
        assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
        assert!(
            verdict
                .violations
                .iter()
                .any(|violation| violation.kind == EditCageViolationKind::InvalidPolicy)
        );
    }
    Ok(())
}

#[test]
fn deserialized_path_rules_reuse_the_repository_path_validator() -> Result<(), String> {
    let rule = r#"{"path":"./tests/pricing.rs","scope":"exact"}"#;
    let normalized =
        serde_json::from_str::<CagePathRule>(rule).map_err(|error| error.to_string())?;
    assert_eq!(normalized.path, "tests/pricing.rs");
    assert_eq!(normalized.scope, CagePathScope::Exact);
    // A backslash is a separator on Windows and a file-name byte on Unix
    // (#15908): the rule names the path Git reports on this platform.
    let backslash =
        serde_json::from_str::<CagePathRule>(r#"{"path":"tests\\pricing.rs","scope":"exact"}"#)
            .map_err(|error| error.to_string())?;
    assert_eq!(
        backslash.path,
        if cfg!(unix) {
            "tests\\pricing.rs"
        } else {
            "tests/pricing.rs"
        }
    );

    for invalid in [
        r#"{"path":"../tests/pricing.rs","scope":"exact"}"#,
        r#"{"path":"/tests/pricing.rs","scope":"exact"}"#,
    ] {
        require_invalid_json::<CagePathRule>(invalid)?;
    }
    let drive_path = format!("{}:\\tests\\pricing.rs", 'C');
    let drive_rule = serde_json::json!({"path": drive_path, "scope": "exact"});
    let drive_rule = serde_json::to_string(&drive_rule).map_err(|error| error.to_string())?;
    require_invalid_json::<CagePathRule>(&drive_rule)?;
    Ok(())
}

#[test]
fn deserialized_path_changes_reject_incoherent_rename_shapes() -> Result<(), String> {
    let renamed = serde_json::from_str::<AttemptPathChange>(
        r#"{"path":"tests/new.rs","kind":"renamed","previous_path":"tests/old.rs"}"#,
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(
        renamed,
        AttemptPathChange::renamed("tests/old.rs", "tests/new.rs")
    );

    for invalid in [
        r#"{"path":"tests/new.rs","kind":"renamed"}"#,
        r#"{"path":"tests/new.rs","kind":"modified","previous_path":"tests/old.rs"}"#,
    ] {
        require_invalid_json::<AttemptPathChange>(invalid)?;
    }
    Ok(())
}

#[test]
fn malformed_in_memory_change_shape_cannot_fabricate_target_movement() -> Result<(), String> {
    let mut authored_tests_policy = policy()?;
    authored_tests_policy.allowed_edit_surface = vec![CagePathRule::subtree("tests")?];
    let malformed_change = AttemptPathChange {
        path: PathBuf::from("tests/other.rs"),
        kind: AttemptPathChangeKind::Modified,
        previous_path: Some(PathBuf::from("tests/pricing.rs")),
        after_state: None,
    };

    let verdict = evaluate_edit_cage(
        &authored_tests_policy,
        &AttemptDelta {
            comparable: true,
            inline_test_region: None,
            external_test_file_region: None,
            changes: vec![malformed_change],
        },
    );

    assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
    assert_eq!(
        verdict.changed_paths,
        vec!["tests/other.rs".to_string(), "tests/pricing.rs".to_string()]
    );
    assert!(verdict.violations.iter().any(|violation| {
        violation.kind == EditCageViolationKind::InvalidDelta && violation.path == "tests/other.rs"
    }));
    Ok(())
}

#[test]
fn parent_drive_and_unc_paths_fail_closed() -> Result<(), String> {
    let drive_path = format!("{}:\\tests\\pricing.rs", 'C');
    let unc_path = ["", "", "server", "share", "test.rs"].join("\\");
    // `..\` and a leading `\` fail closed on every host, including Unix
    // where they are legal file-name bytes (#15908).
    let backslash_parent = ["..", "tests", "pricing.rs"].join("\\");
    for path in [
        "../tests/pricing.rs".to_string(),
        backslash_parent,
        drive_path,
        unc_path,
    ] {
        let verdict = evaluate_edit_cage(
            &policy()?,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![AttemptPathChange::modified(path)],
            },
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
        assert!(
            verdict.violations.iter().any(|violation| {
                violation.kind == EditCageViolationKind::InvalidOrEscapingPath
            })
        );
    }
    Ok(())
}

#[test]
fn incomparable_delta_never_manufactures_compliance() -> Result<(), String> {
    let verdict = evaluate_edit_cage(
        &policy()?,
        &AttemptDelta {
            comparable: false,
            inline_test_region: None,
            external_test_file_region: None,
            changes: vec![AttemptPathChange::modified("tests/pricing.rs")],
        },
    );
    assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
    assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
    assert!(verdict.violations.is_empty());
    Ok(())
}

/// `--literal-pathspecs`: a target whose name contains glob metacharacters
/// must not match a sibling entry (the sibling sorts first here, so the
/// first listed entry would otherwise carry the wrong object id).
#[test]
fn inline_target_check_treats_glob_characters_literally() -> Result<(), String> {
    let fixture = git_fixture("literal-pathspec")?;
    fs::write(fixture.root.join("fA.rs"), "pub fn decoy() {}\n")
        .map_err(|err| format!("write decoy: {err}"))?;
    fs::write(fixture.root.join("f[AB].rs"), "pub fn target() {}\n")
        .map_err(|err| format!("write target: {err}"))?;
    git_ok(&fixture.root, &["add", "."])?;
    git_ok(&fixture.root, &["commit", "-qm", "glob names"])?;
    assert!(
        !inline_target_is_uncommitted(&fixture.root, "f[AB].rs"),
        "a committed, unchanged target was judged uncommitted via a glob sibling"
    );
    Ok(())
}

/// `diff.ignoreSubmodules=all` must not hide a committed gitlink change
/// from the changed-path set.
#[test]
fn committed_changes_keep_a_gitlink_bump_under_ignore_submodules_all() -> Result<(), String> {
    let fixture = git_fixture("gitlink-committed")?;
    let baseline = git_text(&fixture.root, &["rev-parse", "HEAD"])?;
    git_ok(
        &fixture.root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            "160000,2222222222222222222222222222222222222222,vendor/lib",
        ],
    )?;
    git_ok(&fixture.root, &["commit", "-qm", "gitlink"])?;
    let current = git_text(&fixture.root, &["rev-parse", "HEAD"])?;
    // Older Git needs the gitlink visible while committing the fixture.
    git_ok(&fixture.root, &["config", "diff.ignoreSubmodules", "all"])?;
    let changes = committed_changes(&fixture.root, &baseline, &current)?;
    let paths: Vec<_> = changes
        .unwrap_or_default()
        .into_iter()
        .map(|change| change.path)
        .collect();
    assert_eq!(paths, vec![PathBuf::from("vendor/lib")]);
    Ok(())
}

/// #15488, #16428: the attempt refuses every root that is not the exact Git
/// top-level, so a Cargo workspace member and a nested Cargo project the
/// enclosing workspace does not claim both name the top-level, and the
/// top-level itself names nothing.
#[test]
fn every_root_below_the_git_top_level_names_the_top_level() -> Result<(), String> {
    let fixture = git_fixture("workspace-member")?;
    let top =
        fs::canonicalize(&fixture.root).map_err(|err| format!("canonicalize fixture: {err}"))?;
    fs::write(
        top.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/member\"]\n",
    )
    .map_err(|err| format!("write workspace manifest: {err}"))?;
    let member = top.join("crates/member");
    fs::create_dir_all(member.join("src")).map_err(|err| format!("create member: {err}"))?;
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"member\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|err| format!("write member manifest: {err}"))?;
    fs::write(member.join("src/lib.rs"), "pub fn price() {}\n")
        .map_err(|err| format!("write member source: {err}"))?;
    let standalone = top.join("fixtures/standalone/input");
    fs::create_dir_all(standalone.join("src"))
        .map_err(|err| format!("create standalone: {err}"))?;
    fs::write(
        standalone.join("Cargo.toml"),
        "[package]\nname = \"standalone\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|err| format!("write standalone manifest: {err}"))?;
    fs::write(standalone.join("src/lib.rs"), "pub fn price() {}\n")
        .map_err(|err| format!("write standalone source: {err}"))?;
    git_ok(&top, &["add", "."])?;
    git_ok(&top, &["commit", "-qm", "workspace"])?;

    assert_eq!(
        exact_git_top_level_above(&member),
        Some(top.clone()),
        "a workspace member root must stay a subdirectory root"
    );
    assert_eq!(
        exact_git_top_level_above(&standalone),
        Some(top.clone()),
        "an unclaimed nested Cargo project is still below the top-level the attempt needs"
    );
    assert_eq!(
        exact_git_top_level_above(&top),
        None,
        "the top-level itself names nothing"
    );
    Ok(())
}
