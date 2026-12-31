#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::{
    is_request_file, parse_pr_comments_existing_options, parse_pr_comments_requests_options,
    pr_comments_existing, pr_comments_requests, pr_comments_summary, validate_out_dir,
    validate_out_file,
};
// Only the unix planted-leaf-link test calls this; importing it
// unconditionally is an unused import on Windows.
#[cfg(unix)]
use super::store_raw_copy;
use std::path::{Path, PathBuf};

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| arg.to_string()).collect()
}

fn scratch(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "ripr-pr-comments-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ))
}

#[test]
fn only_request_files_are_cleared() {
    for owned in [
        "requests.tsv",
        "01-patch.json",
        "12-post.json",
        "100-post.json",
    ] {
        assert!(is_request_file(owned), "{owned}");
    }
    for other in [
        "lib.rs",
        "1-post.json",
        "01-get.json",
        "ab-post.json",
        "01-post.json.bak",
    ] {
        assert!(!is_request_file(other), "{other}");
    }
}

fn parse(out_dir: &str) -> Result<String, String> {
    let args: Vec<String> = [
        "--pull-request",
        "7",
        "--head-sha",
        "abc",
        "--out-dir",
        out_dir,
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    parse_pr_comments_requests_options(&args).map(|options| options.out_dir.display().to_string())
}

/// The run clears --output-dir, so only a dedicated directory under --root
/// may be named.
#[test]
fn requests_out_dir_must_stay_inside_the_root() {
    assert_eq!(
        parse("target/ripr/review/publish"),
        Ok("target/ripr/review/publish".to_string())
    );
    assert_eq!(parse("./out"), Ok("./out".to_string()));
    for escaping in ["/tmp/publish", "../sibling", "target/../..", ".", "a\tb"] {
        assert!(parse(escaping).is_err(), "{escaping} was accepted");
    }
}

fn parse_existing_out(out: &str) -> Result<String, String> {
    parse_pr_comments_existing_options(&strings(&["--out", out]))
        .map(|options| options.out.display().to_string())
}

/// `existing --out` writes one file, so only a relative path inside --root
/// may be named (#6789).
#[test]
fn existing_out_must_stay_inside_the_root() {
    assert_eq!(
        parse_existing_out("target/ripr/review/existing-comments.json"),
        Ok("target/ripr/review/existing-comments.json".to_string())
    );
    assert_eq!(parse_existing_out("./o.json"), Ok("./o.json".to_string()));
    for escaping in [
        "/tmp/o.json",
        "../sibling.json",
        "target/../x.json",
        ".",
        "a\tb",
        "a\rb",
        "a\nb",
    ] {
        assert!(
            parse_existing_out(escaping).is_err(),
            "{escaping:?} was accepted"
        );
    }
}

/// A `publish` symlink to a directory outside --root is refused before
/// anything there is removed or written.
#[cfg(unix)]
#[test]
fn requests_refuse_an_out_dir_that_links_outside_the_root() -> Result<(), String> {
    use std::fs;
    let base = std::env::temp_dir().join(format!(
        "ripr-pr-comments-link-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    let root = base.join("root");
    let external = base.join("external");
    let review = root.join("target/ripr/review");
    fs::create_dir_all(&review).map_err(|err| err.to_string())?;
    fs::create_dir_all(&external).map_err(|err| err.to_string())?;
    fs::write(review.join("comment-publish-plan.json"), "{}").map_err(|err| err.to_string())?;
    let sentinel = external.join("requests.tsv");
    fs::write(&sentinel, "keep\n").map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&external, review.join("publish")).map_err(|err| err.to_string())?;

    let args: Vec<String> = [
        "--root",
        &root.display().to_string(),
        "--pull-request",
        "7",
        "--head-sha",
        "abc",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    let result = pr_comments_requests(&args);
    let kept = fs::read_to_string(&sentinel).map_err(|err| err.to_string());
    let entries = fs::read_dir(&external).map(Iterator::count);
    let _ = fs::remove_dir_all(&base);

    let err = match result {
        Ok(()) => return Err("a linked --output-dir was accepted".to_string()),
        Err(err) => err,
    };
    assert!(err.contains("cannot pass through a link"), "{err}");
    assert_eq!(kept?, "keep\n");
    assert_eq!(entries.map_err(|err| err.to_string())?, 1);
    Ok(())
}

/// A `--out` path that passes through a symlink to a directory outside
/// --root is refused before anything there is written.
#[cfg(unix)]
#[test]
fn existing_refuses_an_out_that_links_outside_the_root() -> Result<(), String> {
    use std::fs;
    let base = scratch("existing-link");
    let root = base.join("root");
    let external = base.join("external");
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    fs::create_dir_all(&external).map_err(|err| err.to_string())?;
    fs::write(root.join("pages.json"), "[]").map_err(|err| err.to_string())?;
    let sentinel = external.join("keep.txt");
    fs::write(&sentinel, "keep\n").map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&external, root.join("leak")).map_err(|err| err.to_string())?;

    let result = pr_comments_existing(&strings(&[
        "--root",
        &root.display().to_string(),
        "--raw",
        "pages.json",
        "--out",
        "leak/existing.json",
    ]));
    let kept = fs::read_to_string(&sentinel).map_err(|err| err.to_string());
    let leaked = external.join("existing.json").exists();
    let _ = fs::remove_dir_all(&base);

    let err = match result {
        Ok(()) => return Err("a linked --out was accepted".to_string()),
        Err(err) => err,
    };
    assert!(err.contains("cannot pass through a link"), "{err}");
    assert_eq!(kept?, "keep\n");
    assert!(
        !leaked,
        "existing-comment metadata was written through the link"
    );
    Ok(())
}

/// A dangling `requests.tsv` link inside the request directory is
/// removed, not written through.
#[cfg(unix)]
#[test]
fn requests_replace_a_linked_manifest_instead_of_writing_through_it() -> Result<(), String> {
    use std::fs;
    let base = std::env::temp_dir().join(format!(
        "ripr-pr-comments-manifest-link-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    let root = base.join("root");
    let outside = base.join("outside.tsv");
    let publish = root.join("target/ripr/review/publish");
    fs::create_dir_all(&publish).map_err(|err| err.to_string())?;
    fs::write(
        root.join("target/ripr/review/comment-publish-plan.json"),
        "{}",
    )
    .map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&outside, publish.join("requests.tsv"))
        .map_err(|err| err.to_string())?;

    let args: Vec<String> = [
        "--root",
        &root.display().to_string(),
        "--pull-request",
        "7",
        "--head-sha",
        "abc",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    let result = pr_comments_requests(&args);
    let leaked = outside.exists();
    let manifest_is_plain = fs::symlink_metadata(publish.join("requests.tsv"))
        .map(|metadata| metadata.file_type().is_file());
    let _ = fs::remove_dir_all(&base);

    result?;
    assert!(!leaked, "the manifest was written through the link");
    assert!(manifest_is_plain.map_err(|err| err.to_string())?);
    Ok(())
}

#[test]
fn out_dir_validation_is_lexical() {
    for allowed in ["publish", "./out", "target/ripr/review/publish", "a/./b"] {
        assert_eq!(validate_out_dir(Path::new(allowed)), Ok(()), "{allowed}");
    }
    for refused in [
        "/tmp/publish",
        "../sibling",
        "target/../..",
        ".",
        "./.",
        "",
        "a\tb",
        "a\rb",
        "a\nb",
    ] {
        assert!(
            validate_out_dir(Path::new(refused)).is_err(),
            "{refused:?} was accepted"
        );
    }
}

#[test]
fn existing_out_validation_is_lexical() {
    for allowed in [
        "existing-comments.json",
        "./o.json",
        "target/ripr/review/existing-comments.json",
        "a/./b.json",
    ] {
        assert_eq!(validate_out_file(Path::new(allowed)), Ok(()), "{allowed}");
    }
    for refused in [
        "/tmp/o.json",
        "../sibling.json",
        "target/../x.json",
        ".",
        "./.",
        "",
        "a\tb",
        "a\rb",
        "a\nb",
    ] {
        assert!(
            validate_out_file(Path::new(refused)).is_err(),
            "{refused:?} was accepted"
        );
    }
}

/// Both values land in an API path or payload, so only a number and a
/// hex SHA pass.
#[test]
fn requests_refuse_a_pull_request_or_head_sha_of_another_shape() {
    let parse = |pull_request: &str, head_sha: &str| {
        parse_pr_comments_requests_options(&strings(&[
            "--pull-request",
            pull_request,
            "--head-sha",
            head_sha,
        ]))
    };
    assert_eq!(parse("7", "abc123").err(), None);
    for pull_request in ["7/../x", "", "-1", "7 ", "0x7"] {
        let err = parse(pull_request, "abc").err();
        assert!(
            err.as_deref()
                .is_some_and(|err| err.contains("needs --pull-request N")),
            "{pull_request:?}: {err:?}"
        );
    }
    for head_sha in ["", "xyz", "abc/../x", "abc def", "g1"] {
        let err = parse("7", head_sha).err();
        assert!(
            err.as_deref()
                .is_some_and(|err| err.contains("needs --head-sha SHA")),
            "{head_sha:?}: {err:?}"
        );
    }
    let missing = parse_pr_comments_requests_options(&strings(&["--head-sha", "abc"]));
    assert!(
        missing
            .err()
            .is_some_and(|err| err.contains("needs --pull-request N")),
        "a missing --pull-request was accepted"
    );
}

/// A rerun whose plan is not safe clears the request files an earlier
/// run left, so the workflow replays nothing stale.
#[test]
fn a_rerun_with_an_unsafe_plan_leaves_no_stale_requests() -> Result<(), String> {
    use std::fs;
    let root = scratch("stale");
    let review = root.join("target/ripr/review");
    let publish = review.join("publish");
    fs::create_dir_all(&publish).map_err(|err| err.to_string())?;
    let plan = review.join("comment-publish-plan.json");
    let args = strings(&[
        "--root",
        &root.display().to_string(),
        "--pull-request",
        "7",
        "--head-sha",
        "abc",
    ]);

    fs::write(
        &plan,
        r#"{"summary": {"safe_to_publish": true, "publishable": 1},
                "operations": [{"operation": "update", "safe_to_publish": true,
                  "existing_comment_id": 9, "dedupe_key": "k", "body": "card"}]}"#,
    )
    .map_err(|err| err.to_string())?;
    let first = pr_comments_requests(&args);
    let first_wrote = publish.join("01-patch.json").is_file();
    let first_manifest = fs::read_to_string(publish.join("requests.tsv"));

    fs::write(&plan, r#"{"summary": {"safe_to_publish": false}}"#)
        .map_err(|err| err.to_string())?;
    fs::write(publish.join("notes.txt"), "mine\n").map_err(|err| err.to_string())?;
    let rerun = pr_comments_requests(&args);
    let stale = publish.join("01-patch.json").exists();
    let manifest = fs::read_to_string(publish.join("requests.tsv"));
    let kept = fs::read_to_string(publish.join("notes.txt"));
    let _ = fs::remove_dir_all(&root);

    first?;
    assert!(first_wrote, "the first run wrote no PATCH request");
    assert!(
        first_manifest
            .map_err(|err| err.to_string())?
            .starts_with("PATCH\tpulls/comments/9\t")
    );
    rerun?;
    assert!(!stale, "the rerun left 01-patch.json behind");
    assert_eq!(manifest.map_err(|err| err.to_string())?, "");
    assert_eq!(kept.map_err(|err| err.to_string())?, "mine\n");
    Ok(())
}

#[test]
fn existing_reads_a_raw_file_and_writes_the_named_output() -> Result<(), String> {
    use std::fs;
    let root = scratch("existing");
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    fs::write(
        root.join("pages.json"),
        r#"[[{"id": 4, "user": {"login": "github-actions[bot]", "type": "Bot"},
                 "path": "a.rs", "line": 3, "body": "<!-- ripr:dedupe=k -->"},
                {"id": 5, "user": {"login": "someone", "type": "User"},
                 "path": "a.rs", "line": 3, "body": "<!-- ripr:dedupe=k -->"}]]"#,
    )
    .map_err(|err| err.to_string())?;
    let result = pr_comments_existing(&strings(&[
        "--root",
        &root.display().to_string(),
        "--raw",
        "pages.json",
        "--out",
        "out/existing.json",
    ]));
    let written = fs::read_to_string(root.join("out/existing.json"));
    let default_written = root
        .join("target/ripr/review/existing-comments.json")
        .exists();
    let missing = pr_comments_existing(&strings(&[
        "--root",
        &root.display().to_string(),
        "--raw",
        "absent.json",
    ]));
    let _ = fs::remove_dir_all(&root);

    result?;
    let written: serde_json::Value = serde_json::from_str(&written.map_err(|err| err.to_string())?)
        .map_err(|err| err.to_string())?;
    assert_eq!(written["comments"].as_array().map(Vec::len), Some(1));
    assert_eq!(written["comments"][0]["comment_id"], 4);
    assert!(!default_written, "--out was ignored");
    assert!(
        missing
            .err()
            .is_some_and(|err| err.contains("could not read") && err.contains("absent.json"))
    );
    Ok(())
}

#[test]
fn summary_refuses_a_guidance_head_mismatch_before_writing() -> Result<(), String> {
    use std::fs;
    let root = scratch("summary-head-mismatch");
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    fs::write(
        root.join("g.json"),
        r#"{"head": "HEAD", "run_receipt": {"head_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            "comments": [{"seam": {"file": "src/lib.rs", "line": 1}, "owner": "owner",
                "kind": "exposed", "missing_discriminator": "assert the boundary"}],
            "summary": {"summary_only": 0},
            "analysis_outcome": {"analysis_complete": true}}"#,
    )
    .map_err(|err| err.to_string())?;
    let root_arg = root.display().to_string();
    let args = |head_sha: &str| {
        strings(&[
            "--root",
            &root_arg,
            "--pr-guidance",
            "g.json",
            "--pull-request",
            "7",
            "--head-sha",
            head_sha,
        ])
    };
    let mismatched = super::pr_comments_summary(&args("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"));
    let wrote_after_mismatch = root.join("target/ripr/review/summary/summary.tsv").exists();
    let matching = super::pr_comments_summary(&args("aaaaaaaa"));
    let control_manifest = fs::read_to_string(root.join("target/ripr/review/summary/summary.tsv"));
    let control_request =
        fs::read_to_string(root.join("target/ripr/review/summary/summary-request.json"));
    let _ = fs::remove_dir_all(&root);

    assert!(
        mismatched.err().is_some_and(|err| {
            err.contains("pr identity mismatch")
                && err.contains("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
                && err.contains("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        }),
        "a guidance/head mismatch was accepted"
    );
    assert!(
        !wrote_after_mismatch,
        "a request was written for a mismatched head"
    );
    matching?;
    assert!(
        !control_manifest.map_err(|err| err.to_string())?.is_empty(),
        "a finding should produce a summary request manifest"
    );
    assert!(
        control_request
            .map_err(|err| err.to_string())?
            .contains("aaaaaaa"),
        "the matching-head control lost its head attribution"
    );
    Ok(())
}

#[test]
fn summary_refuses_a_malformed_raw_page_file() -> Result<(), String> {
    use std::fs;
    let root = scratch("summary-malformed");
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    fs::write(
        root.join("g.json"),
        r#"{"comments": [], "summary": {"summary_only": 0}, "analysis_outcome": {"analysis_complete": true}}"#,
    )
    .map_err(|err| err.to_string())?;
    fs::write(root.join("pages.json"), "not json").map_err(|err| err.to_string())?;
    let result = super::pr_comments_summary(&strings(&[
        "--root",
        &root.display().to_string(),
        "--pr-guidance",
        "g.json",
        "--raw",
        "pages.json",
        "--pull-request",
        "7",
        "--head-sha",
        "abc",
    ]));
    let wrote = root.join("target/ripr/review/summary/summary.tsv").exists();
    let _ = fs::remove_dir_all(&root);
    assert!(
        result.err().is_some_and(|err| err.contains("pages.json")),
        "a malformed page file was accepted"
    );
    assert!(!wrote, "a request was written after a malformed page file");
    Ok(())
}

#[test]
fn existing_parses_its_flags_and_refuses_unknown_ones() {
    let parsed = parse_pr_comments_existing_options(&strings(&[
        "--root", "r", "--raw", "-", "--out", "o.json",
    ]));
    assert_eq!(
        parsed.map(|options| (options.root, options.raw, options.out)),
        Ok((
            PathBuf::from("r"),
            PathBuf::from("-"),
            PathBuf::from("o.json")
        ))
    );
    let unknown = parse_pr_comments_existing_options(&strings(&["--plan", "x"]));
    assert!(
        unknown
            .err()
            .is_some_and(|err| err.contains("pr-comments existing") && err.contains("--plan")),
        "an unknown flag was accepted"
    );
    assert!(
        parse_pr_comments_existing_options(&strings(&["--out"]))
            .err()
            .is_some()
    );
    assert!(
        parse_pr_comments_existing_options(&strings(&["--raw", ""]))
            .err()
            .is_some()
    );
}

#[cfg(unix)]
#[test]
fn raw_copy_refuses_a_planted_leaf_link_and_writes_a_normal_leaf() -> Result<(), String> {
    use std::fs;
    let base = scratch("raw-leaf-link");
    let root = base.join("root");
    let review = root.join("target/ripr/review");
    fs::create_dir_all(&review).map_err(|err| err.to_string())?;
    // Positive control: a normal checkout writes the raw copy.
    store_raw_copy(&root, b"[1]")?;
    let written = fs::read_to_string(review.join("existing-comments.raw.json"))
        .map_err(|err| err.to_string())?;
    assert_eq!(written, "[1]");
    // Hostile: the leaf is a link to an outside file.
    let sentinel = base.join("outside.json");
    fs::write(&sentinel, "ORIG").map_err(|err| err.to_string())?;
    let leaf = review.join("existing-comments.raw.json");
    fs::remove_file(&leaf).map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&sentinel, &leaf).map_err(|err| err.to_string())?;
    let result = store_raw_copy(&root, b"[]");
    let kept = fs::read_to_string(&sentinel).map_err(|err| err.to_string());
    let _ = fs::remove_dir_all(&base);
    assert!(result.is_err(), "planted leaf link was followed");
    assert_eq!(kept?, "ORIG");
    Ok(())
}

#[cfg(unix)]
#[test]
fn existing_refuses_a_target_ripr_review_link_before_writing() -> Result<(), String> {
    use std::fs;
    let base = scratch("review-dir-link");
    let root = base.join("root");
    let external = base.join("external");
    fs::create_dir_all(root.join("target/ripr")).map_err(|err| err.to_string())?;
    fs::create_dir_all(&external).map_err(|err| err.to_string())?;
    fs::write(root.join("pages.json"), "[]").map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&external, root.join("target/ripr/review"))
        .map_err(|err| err.to_string())?;
    let result = pr_comments_existing(&strings(&[
        "--root",
        &root.display().to_string(),
        "--raw",
        "pages.json",
    ]));
    let leaked = fs::read_dir(&external)
        .map_err(|err| err.to_string())?
        .count();
    let _ = fs::remove_dir_all(&base);
    assert!(result.is_err_and(|err| err.contains("refusing to write ripr output")));
    assert_eq!(leaked, 0, "output escaped through target/ripr/review");
    Ok(())
}

/// Unit proof of the manifest writer only: it refuses a planted leaf link.
/// (The commands also remove their own owned manifest links before
/// writing, so this is defense in depth, not a command-level claim.)
#[cfg(unix)]
#[test]
fn manifest_writer_refuses_a_planted_link() -> Result<(), String> {
    use std::fs;
    let base = scratch("manifest-link");
    let root = base.join("root");
    let out = root.join("target/ripr/review/summary");
    fs::create_dir_all(&out).map_err(|err| err.to_string())?;
    let sentinel = base.join("outside.tsv");
    fs::write(&sentinel, "ORIG").map_err(|err| err.to_string())?;
    // Positive control: a regular manifest is written.
    super::write_manifest(&out.join("ok.tsv"), "row\n", "test")?;
    let control = fs::read_to_string(out.join("ok.tsv")).map_err(|err| err.to_string());
    std::os::unix::fs::symlink(&sentinel, out.join("summary.tsv"))
        .map_err(|err| err.to_string())?;
    let refused = super::write_manifest(&out.join("summary.tsv"), "row\n", "test");
    let kept = fs::read_to_string(&sentinel).map_err(|err| err.to_string());
    let _ = fs::remove_dir_all(&base);
    assert_eq!(control?, "row\n");
    assert!(refused.is_err(), "planted manifest link was followed");
    assert_eq!(kept?, "ORIG");
    Ok(())
}

#[cfg(unix)]
fn review_link_workspace(label: &str) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let base = scratch(label);
    let root = base.join("root");
    let external = base.join("external");
    std::fs::create_dir_all(root.join("target/ripr")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(&external).map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&external, root.join("target/ripr/review"))
        .map_err(|err| err.to_string())?;
    Ok((base, root, external))
}

#[cfg(unix)]
#[test]
fn requests_refuse_a_target_ripr_review_link() -> Result<(), String> {
    let (base, root, external) = review_link_workspace("requests-review-link")?;
    let result = pr_comments_requests(&strings(&[
        "--root",
        &root.display().to_string(),
        "--pull-request",
        "1",
        "--head-sha",
        "abc123",
    ]));
    let leaked = std::fs::read_dir(&external)
        .map_err(|e| e.to_string())?
        .count();
    let _ = std::fs::remove_dir_all(&base);
    assert!(result.is_err_and(|err| err.contains("refusing to write ripr output")));
    assert_eq!(leaked, 0);
    Ok(())
}

#[cfg(unix)]
#[test]
fn summary_refuses_a_target_ripr_review_link() -> Result<(), String> {
    let (base, root, external) = review_link_workspace("summary-review-link")?;
    let result = super::pr_comments_summary(&strings(&[
        "--root",
        &root.display().to_string(),
        "--pull-request",
        "1",
        "--head-sha",
        "abc123",
    ]));
    let leaked = std::fs::read_dir(&external)
        .map_err(|e| e.to_string())?
        .count();
    let _ = std::fs::remove_dir_all(&base);
    assert!(result.is_err_and(|err| err.contains("refusing to write ripr output")));
    assert_eq!(leaked, 0);
    Ok(())
}

/// What the `pr-comments` inputs hold is posted on the pull request, so a
/// relative input that a link takes outside `--root` is refused and nothing is
/// written. A link that stays inside the root is read (#17514).
#[cfg(unix)]
#[test]
fn inputs_linked_outside_the_root_are_refused() -> Result<(), String> {
    type Command = fn(&[String]) -> Result<(), String>;
    let cases: [(&str, Command, &[&str], &str); 4] = [
        (
            "existing",
            pr_comments_existing,
            &["--raw", "linked.json", "--out", "out/existing.json"],
            "--raw",
        ),
        (
            "requests",
            pr_comments_requests,
            &["--plan", "linked.json", "--output-dir", "out"],
            "--plan",
        ),
        (
            "summary guidance",
            pr_comments_summary,
            &["--pr-guidance", "linked.json", "--output-dir", "out"],
            "--pr-guidance",
        ),
        (
            "summary raw",
            pr_comments_summary,
            &[
                "--pr-guidance",
                "inside.json",
                "--raw",
                "linked.json",
                "--output-dir",
                "out",
            ],
            "--raw",
        ),
    ];
    for (name, command, inputs, flag) in cases {
        for outside in [true, false] {
            let base = scratch("linked-input");
            let root = base.join("root");
            std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
            std::fs::write(root.join("inside.json"), "{}").map_err(|err| err.to_string())?;
            std::fs::write(base.join("outside.json"), "{}").map_err(|err| err.to_string())?;
            let target = if outside {
                base.join("outside.json")
            } else {
                root.join("inside.json")
            };
            std::os::unix::fs::symlink(target, root.join("linked.json"))
                .map_err(|err| err.to_string())?;

            let mut args = vec!["--root".to_string(), root.display().to_string()];
            args.extend(strings(inputs));
            if name != "existing" {
                args.extend(strings(&["--pull-request", "7", "--head-sha", "abc"]));
            }
            let result = command(&args);
            let wrote = root.join("out").exists();
            let _ = std::fs::remove_dir_all(&base);
            match result {
                Err(err) if outside => {
                    assert!(
                        err.contains(&format!(
                            "{flag} linked.json resolves outside the repository root"
                        )),
                        "{name}: {err}"
                    );
                    assert!(!wrote, "{name} wrote output for a refused input");
                }
                Ok(()) if !outside => assert!(wrote, "{name} wrote nothing"),
                other => return Err(format!("{name}, outside: {outside}: {other:?}")),
            }
        }
    }
    Ok(())
}
