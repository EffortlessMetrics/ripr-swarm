use super::{assert_success, run_ripr};
use std::path::Path;
use std::process::Output;

fn outcome(before: &Path, after: &Path, format: &str) -> Output {
    let output = run_ripr(&[
        "outcome",
        "--before",
        &before.to_string_lossy(),
        "--after",
        &after.to_string_lossy(),
        "--format",
        format,
    ]);
    assert_success(&output);
    output
}

#[cfg(feature = "lang-python")]
#[test]
fn outcome_discloses_heads_from_real_check_reports() -> Result<(), Box<dyn std::error::Error>> {
    use super::{commit_repair_fixture, git_stdout, init_git_fixture_repo, run_git};

    let scratch = tempfile::tempdir()?;
    let repo = scratch.path().join("repo");
    std::fs::create_dir(&repo)?;
    init_git_fixture_repo(&repo)?;
    std::fs::write(
        repo.join("price.py"),
        "def cheap(price):\n    return price < 10\n",
    )?;
    std::fs::write(
        repo.join("test_price.py"),
        "from price import cheap\n\ndef test_cheap():\n    assert cheap(4)\n",
    )?;
    run_git(&repo, &["add", "."])?;
    commit_repair_fixture(&repo, &["-qm", "base"])?;
    let base = git_stdout(&repo, &["rev-parse", "HEAD"])?;
    std::fs::write(
        repo.join("price.py"),
        "def cheap(price):\n    return price <= 10\n",
    )?;
    commit_repair_fixture(&repo, &["-qam", "change the boundary"])?;

    let capture = |name: &str, source: &str, mode: &str| -> Result<_, Box<dyn std::error::Error>> {
        let head = git_stdout(&repo, &["rev-parse", "HEAD"])?;
        let output = run_ripr(&[
            "check",
            "--root",
            &repo.to_string_lossy(),
            "--base",
            &base,
            mode,
            "--json",
        ]);
        assert_success(&output);
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(report["head"]["source"], source);
        assert_eq!(report["head"]["commit"], head);
        assert!(
            report["findings"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        );
        let path = scratch.path().join(name);
        std::fs::write(&path, output.stdout)?;
        Ok((path, head))
    };
    let (before, first_head) = capture("before.json", "commit", "--committed")?;
    std::fs::write(
        repo.join("test_price.py"),
        "from price import cheap\n\ndef test_cheap():\n    assert cheap(10)\n",
    )?;
    let (dirty, dirty_head) = capture("dirty.json", "working_tree", "--worktree")?;
    commit_repair_fixture(&repo, &["-qam", "test the boundary"])?;
    let (after, after_head) = capture("after.json", "commit", "--committed")?;
    assert_eq!(first_head, dirty_head);
    assert_ne!(first_head, after_head);

    for (path, head, same, disclosure) in [
        (dirty, dirty_head, true, "same commit SHA"),
        (after, after_head, false, "different repository heads"),
    ] {
        let output = outcome(&before, &path, "json");
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(report["inputs"]["before_repository_head"], first_head);
        assert_eq!(report["inputs"]["after_repository_head"], head);
        assert_eq!(report["inputs"]["head_match"], same);
        let stderr = String::from_utf8(output.stderr)?;
        let receipt = &report["review_receipt"]["reviewer_may_believe"];
        assert!(receipt.as_array().is_some_and(|items| {
            items.iter().filter_map(|v| v.as_str()).any(|line| {
                line.contains(disclosure) && line.contains(&first_head) && line.contains(&head)
            })
        }));
        assert!(
            stderr.contains(disclosure) && stderr.contains(&first_head) && stderr.contains(&head)
        );
        let markdown = outcome(&before, &path, "md");
        let markdown = String::from_utf8(markdown.stdout)?;
        let inputs = markdown
            .lines()
            .find(|line| line.starts_with("- repository heads:"))
            .ok_or("missing Inputs head line")?;
        assert!(inputs.contains(&first_head) && inputs.contains(&head));
        if same {
            assert!(markdown.contains("Repository identity is unverified"));
        }
    }
    Ok(())
}

#[test]
fn outcome_discloses_conflicting_and_malformed_fields_on_either_side()
-> Result<(), Box<dyn std::error::Error>> {
    let scratch = tempfile::tempdir()?;
    let a = "1111111111111111111111111111111111111111";
    let b = "2222222222222222222222222222222222222222";
    let stable = scratch.path().join("repo-exposure.json");
    let altered = scratch.path().join("check.json");
    std::fs::write(
        &stable,
        serde_json::to_vec(
            &serde_json::json!({"seams": [], "artifact": {"repository": {"head": a}}}),
        )?,
    )?;
    for (check, legacy, problem) in [
        (serde_json::json!(a), serde_json::json!(a), None),
        (
            serde_json::json!(b),
            serde_json::json!(a),
            Some("conflicting repository heads"),
        ),
        (
            serde_json::Value::Null,
            serde_json::json!(a),
            Some("head.commit malformed"),
        ),
        (
            serde_json::json!(a),
            serde_json::json!(17),
            Some("artifact.repository.head malformed"),
        ),
        (
            serde_json::json!("abcd"),
            serde_json::json!(false),
            Some("head.commit malformed"),
        ),
    ] {
        std::fs::write(
            &altered,
            serde_json::to_vec(
                &serde_json::json!({"findings": [], "head": {"commit": check}, "artifact": {"repository": {"head": legacy}}}),
            )?,
        )?;
        for (before, after, side) in [(&stable, &altered, "after"), (&altered, &stable, "before")] {
            let output = outcome(before, after, "json");
            let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
            if let Some(problem) = problem {
                assert_eq!(report["inputs"]["head_match"], serde_json::Value::Null);
                assert_eq!(
                    report["inputs"][format!("{side}_repository_head")],
                    serde_json::Value::Null
                );
                let stderr = String::from_utf8(output.stderr)?;
                let receipt = report["review_receipt"]["reviewer_may_believe"].to_string();
                let markdown = outcome(before, after, "md");
                let markdown = String::from_utf8(markdown.stdout)?;
                let line = markdown
                    .lines()
                    .find(|line| line.starts_with("- repository heads:"))
                    .ok_or("missing Inputs head line")?;
                for text in [stderr.as_str(), receipt.as_str(), line] {
                    assert!(text.contains(problem) && text.contains(a), "{text}");
                    if check == b {
                        assert!(text.contains(b), "{text}");
                    }
                }
            } else {
                assert_eq!(report["inputs"]["head_match"], true);
            }
        }
    }
    Ok(())
}
