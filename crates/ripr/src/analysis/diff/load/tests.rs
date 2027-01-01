#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
mod head_commit_naming_tests;
use super::*;
use std::fs;
use std::process::Command;

#[test]
fn lossy_owned_utf8_moves_valid_git_diff_bytes() -> Result<(), String> {
    // Valid UTF-8 Git diff bytes use `String::from_utf8` (move) rather than
    // borrowing the full buffer for `from_utf8_lossy` (#5000).
    let bytes = b"diff --git a/x b/x\n".to_vec();
    let expected = String::from_utf8(bytes.clone()).map_err(|err| err.to_string())?;
    assert_eq!(lossy_owned_utf8(bytes), expected);
    Ok(())
}

#[test]
fn lossy_owned_utf8_replaces_invalid_utf8_once() {
    assert_eq!(lossy_owned_utf8(vec![0xff, b'a']), "\u{FFFD}a");
}

#[test]
fn pr_evidence_diff_range_forwards_its_deadline_to_git() -> Result<(), String> {
    // #4363: a zero deadline is refused before spawn with the named
    // timeout error. Dropping the deadline would instead report the
    // missing root as a spawn failure, which this rejects.
    let missing = std::env::temp_dir().join(format!(
        "ripr-pr-evidence-diff-deadline-missing-{}",
        std::process::id()
    ));
    match load_pr_evidence_diff_range_within(&missing, "HEAD~1", "HEAD", Duration::from_mins(5)) {
        Err(err) if !err.starts_with("git_invocation_timeout:") => {}
        other => return Err(format!("control: expected a spawn failure, got {other:?}")),
    }
    match load_pr_evidence_diff_range_within(&missing, "HEAD~1", "HEAD", Duration::ZERO) {
        Err(err) if err.starts_with("git_invocation_timeout:") => Ok(()),
        other => Err(format!("zero deadline must be refused, got {other:?}")),
    }
}

/// Best-effort temp-dir teardown. The `io::Result` is matched with `if let`
/// so a `#[must_use]` cleanup failure is an explicit ignore.
fn ignore_remove_dir_all(path: &Path) {
    if let Ok(()) = fs::remove_dir_all(path) {}
}

#[test]
fn git_root_probe_prefers_missing_git_over_unresolved_base() {
    let probe = classify_git_root_probe(Err(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE));
    assert_eq!(probe, GitRootProbe::GitNotFoundOnPath);
    assert_eq!(
        message_for_git_root_probe(probe, Path::new("/repo")).as_deref(),
        Some(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE)
    );
    assert!(
        !crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE.contains("could not resolve a default base"),
        "PATH diagnosis must not fall through to the default-base text"
    );
    assert!(
        !crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE.contains("Pass `--base"),
        "PATH diagnosis must not send the user to `--base`"
    );
}

#[test]
fn git_root_probe_names_a_non_repo_after_git_ran() {
    assert_eq!(
        classify_git_root_probe(Ok(false)),
        GitRootProbe::NotAWorkTree
    );
    let message =
        message_for_git_root_probe(GitRootProbe::NotAWorkTree, Path::new("/tmp/not-a-repo"));
    assert!(
        message
            .as_deref()
            .is_some_and(|text| text.contains("is not inside a Git work tree")),
        "expected the work-tree diagnosis, got: {message:?}"
    );
    assert!(
        message
            .as_deref()
            .is_some_and(|text| !text.contains("git was not found on PATH")),
        "a git that ran must not steal the PATH diagnosis: {message:?}"
    );
}

#[test]
fn git_root_probe_does_not_invent_a_cause_when_git_ran_inside_a_work_tree() {
    assert_eq!(classify_git_root_probe(Ok(true)), GitRootProbe::Unanswered);
    assert!(
        message_for_git_root_probe(GitRootProbe::Unanswered, Path::new("/repo")).is_none(),
        "an answered work tree must keep the original default-base error"
    );
}

#[test]
fn git_root_probe_does_not_invent_a_cause_on_timeout() {
    let probe = classify_git_root_probe(Err(
        "git_invocation_timeout: git -C /repo [\"rev-parse\"] exceeded 100ms",
    ));
    assert_eq!(probe, GitRootProbe::Unanswered);
    assert!(
        message_for_git_root_probe(probe, Path::new("/repo")).is_none(),
        "a timeout must not be remapped to missing git or a non-repo"
    );
}

#[test]
fn load_diff_from_file_returns_content() -> std::io::Result<()> {
    let dir = unique_fixture_root("load-diff-test")?;
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let diff_file = dir.join("test.diff");
    fs::write(&diff_file, "test content")?;

    let result = load_diff(&dir, None, Some(&diff_file), None);
    assert_eq!(result.as_deref(), Ok("test content"));

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn directory_diff_path_names_the_directory_cause_not_the_os_error() -> std::io::Result<()> {
    // #4376(c): a directory passed as the diff file must be named as a
    // directory, not surfaced as the OS read error ("Access is denied"
    // on Windows, "Is a directory" on Unix).
    let dir = unique_fixture_root("load-diff-directory")?;
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(dir.join("crates"))?;
    let as_diff = dir.join("crates");

    let result = load_diff(&dir, None, Some(&as_diff), None);
    ignore_remove_dir_all(&dir);
    let Err(message) = result else {
        return Err(std::io::Error::other(
            "a directory --diff path must fail to load",
        ));
    };
    assert!(
        message.contains("is a directory, not a unified diff file"),
        "directory cause must be named: {message}"
    );
    assert!(
        message.contains(&as_diff.display().to_string()),
        "the offending path must be named: {message}"
    );
    assert!(
        !message.contains("os error"),
        "the OS error text must not stand in for the cause: {message}"
    );
    Ok(())
}

#[test]
fn diff_file_with_non_utf8_content_loads_like_the_git_route() -> std::io::Result<()> {
    // A Latin-1 line in an unrelated changed file used to refuse the
    // whole `--diff` input ("stream did not contain valid UTF-8") that
    // the git-run route decodes lossily.
    let dir = unique_fixture_root("load-diff-non-utf8")?;
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let diff_path = dir.join("change.diff");
    fs::write(
        &diff_path,
        b"diff --git a/notes.txt b/notes.txt\n--- a/notes.txt\n+++ b/notes.txt\n@@ -1 +1 @@\n-caf\xe9\n+caf\xe9s\ndiff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-fn a() -> bool { 1 > 0 }\n+fn a() -> bool { 1 >= 0 }\n",
    )?;

    let result = load_diff(&dir, None, Some(&diff_path), None);
    ignore_remove_dir_all(&dir);
    let text = result.map_err(std::io::Error::other)?;
    assert!(text.contains("-caf\u{fffd}\n+caf\u{fffd}s\n"), "{text}");
    let files = crate::analysis::diff::parse_unified_diff(&text);
    let rust = files
        .iter()
        .find(|file| file.path == std::path::Path::new("src/lib.rs"))
        .ok_or_else(|| std::io::Error::other("rust file missing from parsed diff"))?;
    assert_eq!(rust.added_lines[0].text, "fn a() -> bool { 1 >= 0 }");
    Ok(())
}

#[test]
fn diff_file_with_raw_non_utf8_path_fails_closed() -> std::io::Result<()> {
    // `quotePath=false` emits raw path bytes; a lossy decode would merge
    // `p_\xff.rs` and `p_\xfe.rs` onto one U+FFFD path (#3601).
    let git_diff = b"diff --git a/src/p_\xff.rs b/src/p_\xff.rs\n--- a/src/p_\xff.rs\n+++ b/src/p_\xff.rs\n@@ -1 +1 @@\n-a\n+b\n".to_vec();
    let plain_diff = b"--- src/p_\xfe.rs\n+++ src/p_\xfe.rs\n@@ -1 +1 @@\n-a\n+b\n".to_vec();
    for bytes in [git_diff, plain_diff] {
        let Err(message) = decode_diff_text("diff from stdin", bytes) else {
            return Err(std::io::Error::other(
                "a raw non-UTF-8 path must fail closed",
            ));
        };
        assert!(message.contains("core.quotePath=true"), "{message}");
    }
    // C-quoted paths are ASCII, so only the hunk payload decodes lossily.
    let quoted =
        b"diff --git \"a/src/p_\\377.rs\" \"b/src/p_\\377.rs\"\n@@ -1 +1 @@\n-caf\xe9\n+b\n"
            .to_vec();
    let text = decode_diff_text("diff from stdin", quoted).map_err(std::io::Error::other)?;
    assert!(text.contains("-caf\u{fffd}"), "{text}");
    Ok(())
}

/// The bytes Windows PowerShell 5.1 writes for `git diff > change.diff`:
/// a byte-order mark, UTF-16 units, and CRLF line ends.
fn utf16_diff_bytes(text: &str, bom: [u8; 2], unit_bytes: fn(u16) -> [u8; 2]) -> Vec<u8> {
    let mut bytes = bom.to_vec();
    for unit in text.replace('\n', "\r\n").encode_utf16() {
        bytes.extend(unit_bytes(unit));
    }
    bytes
}

const UTF16_CASE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-fn a() -> bool { 1 > 0 }\n+fn a() -> bool { \"caf\u{e9} \u{1d11e}\"; 1 >= 0 }\n";

#[test]
fn utf16_diff_with_a_byte_order_mark_decodes_to_its_exact_text() -> std::io::Result<()> {
    // #15907. The astral character proves surrogate pairs decode, not
    // only the ASCII half of each unit. The mark itself is dropped.
    let expected = UTF16_CASE_DIFF.replace('\n', "\r\n");
    for (bom, unit_bytes) in [
        ([0xFF, 0xFE], u16::to_le_bytes as fn(u16) -> [u8; 2]),
        ([0xFE, 0xFF], u16::to_be_bytes),
    ] {
        let bytes = utf16_diff_bytes(UTF16_CASE_DIFF, bom, unit_bytes);
        // Fixture check: these bytes are not the UTF-8 spelling.
        assert_ne!(bytes, expected.as_bytes());
        let text = decode_diff_text("diff from stdin", bytes).map_err(std::io::Error::other)?;
        assert_eq!(text, expected);
    }
    Ok(())
}

#[test]
fn utf16_diff_that_cannot_decode_exactly_fails_closed() -> std::io::Result<()> {
    let whole = utf16_diff_bytes(UTF16_CASE_DIFF, [0xFF, 0xFE], u16::to_le_bytes);
    let truncated = whole[..whole.len() - 1].to_vec();
    // A lone high surrogate in a path: a lossy decode would merge it
    // with every other undecodable name.
    let mut unpaired = vec![0xFF, 0xFE];
    for unit in "--- a/src/p_".encode_utf16().chain([0xD800]) {
        unpaired.extend(unit.to_le_bytes());
    }
    for bytes in [truncated, unpaired] {
        let Err(message) = decode_diff_text("diff file change.diff", bytes) else {
            return Err(std::io::Error::other("inexact UTF-16 must fail closed"));
        };
        assert!(
            message.starts_with("failed to read diff file change.diff: "),
            "{message}"
        );
        assert!(message.contains("git diff --output=<file>"), "{message}");
    }
    Ok(())
}

#[test]
fn utf16_byte_order_mark_with_no_text_fails_closed() -> std::io::Result<()> {
    // #17739: a bare mark is not a diff and must not decode to an empty one.
    for bom in [vec![0xFF, 0xFE], vec![0xFE, 0xFF]] {
        let Err(message) = decode_diff_text("diff file change.diff", bom) else {
            return Err(std::io::Error::other("a bare mark must fail closed"));
        };
        assert!(message.contains("byte-order mark"), "{message}");
    }
    // Control: a mark followed by text still decodes.
    let text = decode_diff_text("diff file change.diff", vec![0xFF, 0xFE, b'a', 0])
        .map_err(std::io::Error::other)?;
    assert_eq!(text, "a");
    Ok(())
}

#[test]
fn utf8_diff_is_not_read_as_utf16() -> std::io::Result<()> {
    // Negative control: a UTF-8 BOM and a first byte that is half of a
    // UTF-16 mark both stay on the byte-preserving UTF-8 route.
    let mut with_utf8_bom = b"\xef\xbb\xbf".to_vec();
    with_utf8_bom.extend(UTF16_CASE_DIFF.as_bytes());
    let text = decode_diff_text("diff from stdin", with_utf8_bom.clone())
        .map_err(std::io::Error::other)?;
    assert_eq!(text.as_bytes(), with_utf8_bom);
    let lone_ff = b"\xff--- not a mark\n".to_vec();
    let text = decode_diff_text("diff from stdin", lone_ff).map_err(std::io::Error::other)?;
    assert_eq!(text, "\u{fffd}--- not a mark\n");
    Ok(())
}

#[test]
fn missing_diff_file_keeps_the_os_read_error() -> std::io::Result<()> {
    // #4376(c) negative control: a path that is not a directory keeps the
    // OS error, so genuine read failures (missing file, ACL denial) are
    // still reported as read failures rather than as the directory cause.
    let dir = unique_fixture_root("load-diff-missing")?;
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let missing = dir.join("absent.diff");

    let result = load_diff(&dir, None, Some(&missing), None);
    ignore_remove_dir_all(&dir);
    let Err(message) = result else {
        return Err(std::io::Error::other("a missing diff file must fail"));
    };
    assert!(
        message.starts_with("failed to read diff file "),
        "{message}"
    );
    assert!(
        message.contains("or `-` to read the diff from stdin"),
        "{message}"
    );
    assert!(message.contains("os error"), "{message}");
    assert!(!message.contains("is a directory"), "{message}");
    Ok(())
}

// The ambient side-prefix and caller-extras controls for the loader's
// `--src-prefix=a/`/`--dst-prefix=b/` identity pins live in
// `super::contract_tests`, the owner for the Git source-patch contract
// (#3850, #4086): they need the shared `Repo` fixture, its hostile-config
// helper and the Windows readonly-bit teardown, none of which this
// module's local fixture helpers provide.

#[test]
// APFS and HFS+ refuse a file name that is not valid UTF-8 (EILSEQ,
// #16104), so the stimulus cannot exist on an Apple host.
#[cfg(all(unix, not(target_vendor = "apple")))]
fn given_quote_path_disabled_repo_when_diff_loaded_then_non_ascii_paths_keep_identity()
-> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    // #3601: with the repo's `core.quotePath=false`, two distinct
    // non-UTF-8 file names reached the loader's lossy UTF-8 decode as
    // one U+FFFD-collapsed string and their changes merged. The
    // loader pins `core.quotePath=true`, so git's own C-quoting
    // carries all non-ASCII names through the decode: valid UTF-8
    // names reconstruct their on-disk identity, and distinct
    // invalid-byte names stay distinct.
    let dir = unique_fixture_root("diff-quote-path-distinct")?;
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["config", "core.quotePath", "false"])?;
    fs::write(dir.join("base.rs"), "pub fn base() -> u32 { 0 }\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "base", "--quiet"])?;
    let base = {
        let output = crate::git::run_git_output_with_deadline(&dir, &["rev-parse", "HEAD"], None)
            .map_err(std::io::Error::other)?;
        if !output.status.success() {
            return Err(std::io::Error::other("git rev-parse HEAD failed"));
        }
        String::from_utf8(output.stdout)
            .map_err(|err| std::io::Error::other(err.to_string()))?
            .trim()
            .to_string()
    };

    let first = dir.join(OsStr::from_bytes(b"pricing_\xff.rs"));
    let second = dir.join(OsStr::from_bytes(b"pricing_\xfe.rs"));
    fs::write(&first, "pub fn first() -> u32 { 1 }\n")?;
    fs::write(&second, "pub fn second() -> u32 { 2 }\n")?;
    fs::write(dir.join("café.rs"), "pub fn third() -> u32 { 3 }\n")?;
    run_git_checked(&dir, &["add", "-A"])?;
    run_git_checked(&dir, &["commit", "-m", "non-ascii filenames", "--quiet"])?;

    let diff = load_diff_range(&dir, &base, "HEAD").map_err(std::io::Error::other)?;
    let files = super::super::parse::parse_unified_diff(&diff);
    let mut paths: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
    paths.sort();

    assert_eq!(
        paths.len(),
        3,
        "distinct non-ASCII names must not collapse at decode: {paths:?} from:\n{diff}"
    );
    assert!(
        paths
            .iter()
            .any(|path| path.as_os_str().as_bytes() == "café.rs".as_bytes()),
        "valid UTF-8 names must decode to their on-disk identity: {paths:?}"
    );
    let invalid: Vec<&PathBuf> = paths
        .iter()
        .filter(|path| {
            path.as_os_str().as_bytes().starts_with(b"pricing_")
                && path.as_os_str().as_bytes().ends_with(b".rs")
        })
        .collect();
    assert_eq!(
        invalid.len(),
        2,
        "distinct invalid-byte names must stay distinct: {paths:?}"
    );
    assert!(
        invalid
            .iter()
            .any(|path| path.as_os_str().as_bytes() == b"pricing_\xff.rs")
            && invalid
                .iter()
                .any(|path| path.as_os_str().as_bytes() == b"pricing_\xfe.rs"),
        "raw invalid bytes must remain distinct in parsed paths: {paths:?}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
// APFS and HFS+ refuse a file name that is not valid UTF-8 (EILSEQ,
// #16104), so the stimulus cannot exist on an Apple host.
#[cfg(all(unix, not(target_vendor = "apple")))]
fn given_quote_path_disabled_repo_when_diff_loaded_then_raw_byte_and_mimic_names_stay_distinct()
-> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    // #3609: an invalid-byte file name and a valid-UTF-8 name that
    // literally spells the octal escape text (`pricing_\377.rs`) are two
    // distinct files. A string-contract decoder renders both as the same
    // octal residue, so their changes merge in the parser's path-keyed
    // map. Decoding through the path type keeps the raw byte native on
    // Unix, so both identities stay byte-distinct end to end, and valid
    // UTF-8 names keep their on-disk identity.
    let dir = unique_fixture_root("diff-raw-byte-vs-mimic-distinct")?;
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["config", "core.quotePath", "false"])?;
    fs::write(dir.join("base.rs"), "pub fn base() -> u32 { 0 }\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "base", "--quiet"])?;
    let base = {
        let output = crate::git::run_git_output_with_deadline(&dir, &["rev-parse", "HEAD"], None)
            .map_err(std::io::Error::other)?;
        if !output.status.success() {
            return Err(std::io::Error::other("git rev-parse HEAD failed"));
        }
        String::from_utf8(output.stdout)
            .map_err(|err| std::io::Error::other(err.to_string()))?
            .trim()
            .to_string()
    };

    let raw_byte = dir.join(OsStr::from_bytes(b"pricing_\xff.rs"));
    // The mimic's name carries the literal backslash characters, not the
    // escaped byte: `pricing_\377.rs` spelled with ordinary ASCII.
    let mimic = dir.join(OsStr::from_bytes(b"pricing_\\377.rs"));
    fs::write(&raw_byte, "pub fn raw_byte() -> u32 { 1 }\n")?;
    fs::write(&mimic, "pub fn mimic() -> u32 { 2 }\n")?;
    fs::write(dir.join("café.rs"), "pub fn third() -> u32 { 3 }\n")?;
    run_git_checked(&dir, &["add", "-A"])?;
    run_git_checked(
        &dir,
        &[
            "commit",
            "-m",
            "raw byte and residue-mimic filenames",
            "--quiet",
        ],
    )?;

    let diff = load_diff_range(&dir, &base, "HEAD").map_err(std::io::Error::other)?;
    let files = super::super::parse::parse_unified_diff(&diff);
    let mut paths: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
    paths.sort();

    assert_eq!(
        paths.len(),
        3,
        "the raw-byte name and its residue mimic must stay distinct: {paths:?} from:\n{diff}"
    );
    assert!(
        paths
            .iter()
            .any(|path| path.as_os_str().as_bytes() == b"pricing_\xff.rs"),
        "the raw-byte name must keep byte 0xFF in its decoded identity: {paths:?}"
    );
    assert!(
        paths
            .iter()
            .any(|path| path.as_os_str().as_bytes() == b"pricing_\\377.rs"),
        "the literal mimic name must keep its own text identity: {paths:?}"
    );
    assert!(
        paths
            .iter()
            .any(|path| path.as_os_str().as_bytes() == "café.rs".as_bytes()),
        "valid UTF-8 names must keep their on-disk identity: {paths:?}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn load_diff_with_missing_file_returns_error() -> std::io::Result<()> {
    let result = load_diff(
        &std::env::current_dir()?,
        None,
        Some(&PathBuf::from("/nonexistent/path/to/file")),
        None,
    );
    result.expect_err("expected diff load to fail for missing file");
    Ok(())
}

// RIPR-SPEC-0084: resolution tests using real temp git repos.

/// Helper: initialise a git repo, create an initial commit, and return the
/// repo root. Uses `--initial-branch` if available; falls back to renaming
/// the default branch via `git symbolic-ref`.
/// A unique fixture root, so two concurrent or overlapping suite runs cannot
/// share a git repo.
///
/// Fixed names are unsafe here beyond the obvious collision: the cleanup
/// ignores a failed `fs::remove_dir_all`, and on Windows that cannot delete
/// a git object store whose files are read-only, so a half-deleted repo
/// would be silently reused by the next run.
fn unique_fixture_root(name: &str) -> std::io::Result<PathBuf> {
    let dir = unique_fixture_path(name);
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// A unique fixture path that is **not** created, for fixtures that need the
/// path to be something other than a directory.
fn unique_fixture_path(name: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "ripr-{name}-{}-{stamp}-{counter}",
        std::process::id()
    ))
}

/// Run one git command and fail with its stderr if it does not succeed.
///
/// `Command::output()?` only propagates a *spawn* failure. A git command
/// that runs and exits nonzero must not be ignored: the fixture would return
/// `Ok(())` having produced a repo with no commit and no refs, and every
/// assertion downstream would then fail for a reason unrelated to what it
/// tests.
fn run_git_checked(dir: &Path, args: &[&str]) -> std::io::Result<String> {
    // A hook-launched test inherits `GIT_DIR`/`GIT_WORK_TREE`, which
    // would point these fixture commands at the caller's repository.
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }
    Err(std::io::Error::other(format!(
        "git {args:?} in {} failed with {:?}: {}{}",
        dir.display(),
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).trim(),
        String::from_utf8_lossy(&output.stdout).trim()
    )))
}

fn init_git_repo(dir: &Path, branch: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    // Try --initial-branch first (git >= 2.28); fall back to symbolic-ref.
    if run_git_checked(dir, &["init", "--initial-branch", branch]).is_err() {
        run_git_checked(dir, &["init"])?;
        run_git_checked(
            dir,
            &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
        )?;
    }
    run_git_checked(dir, &["config", "user.email", "test@example.com"])?;
    run_git_checked(dir, &["config", "user.name", "Test"])?;
    // Signing would make the fixture depend on host gpg configuration.
    run_git_checked(dir, &["config", "commit.gpgsign", "false"])?;
    // Create an initial commit so rev-parse works.
    fs::write(dir.join("README"), "init")?;
    run_git_checked(dir, &["add", "."])?;
    run_git_checked(dir, &["commit", "-m", "init"])?;
    Ok(())
}

#[test]
fn explicit_base_resolves_to_exact_commit_and_unknown_refs_fail_closed() -> std::io::Result<()> {
    let dir = unique_fixture_root("resolve-exact-base")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let expected = String::from_utf8(
        git_ref_output(&dir, "HEAD", None)
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "git HEAD was not resolved")
            })?
            .stdout,
    )
    .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?
    .trim()
    .to_string();

    assert_eq!(
        resolve_base_commit(&dir, Some("HEAD"), None).as_deref(),
        Some(expected.as_str())
    );
    assert_eq!(resolve_base_commit(&dir, Some("missing-base"), None), None);

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_needs_a_history_sharing_other_branch() -> std::io::Result<()> {
    // #7644: the `--base` hedge may only fire when its advice is
    // actionable. A single-branch repository has no candidate; an
    // ancestor branch sharing history is one.
    let dir = unique_fixture_root("another-base-candidate")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    assert!(
        another_base_candidate(&dir, None).is_none(),
        "a lone branch must not count as its own --base candidate"
    );
    assert_eq!(another_base_candidate(&dir, None), None);
    run_git_checked(&dir, &["branch", "base-candidate"])?;
    assert!(
        another_base_candidate(&dir, None).is_none(),
        "an alias at HEAD's own commit must not count as a --base candidate"
    );
    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;
    assert!(
        another_base_candidate(&dir, None).is_some(),
        "an ancestor branch sharing history must count as a --base candidate"
    );
    assert_eq!(
        another_base_candidate(&dir, None).as_deref(),
        Some("base-candidate"),
        "the probe must name the actual candidate a --base repair would use"
    );
    // A descendant branch has HEAD as its merge base: not a candidate.
    run_git_checked(&dir, &["checkout", "-b", "descendant"])?;
    fs::write(dir.join("README"), "third")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "third"])?;
    run_git_checked(&dir, &["checkout", "master"])?;
    run_git_checked(&dir, &["branch", "-D", "base-candidate"])?;
    assert!(
        another_base_candidate(&dir, None).is_none(),
        "a descendant of HEAD must not count as a --base candidate"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_rejects_a_range_that_restores_the_tree() -> std::io::Result<()> {
    // Distinct commits whose net tree change is empty still reproduce
    // the empty result the hedge advises against (#7644).
    let dir = unique_fixture_root("another-base-restored-tree")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "base-candidate"])?;
    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;
    fs::write(dir.join("README"), "init")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "restore"])?;
    assert!(
        another_base_candidate(&dir, None).is_none(),
        "a range restoring the merge-base tree must not count as a --base candidate"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_ignores_changes_outside_the_analysis_root() -> std::io::Result<()> {
    // The analysis loader scopes its diff to `root` (`--relative`);
    // the probe must agree, or a branch differing only in a sibling
    // package advises a `--base` that reproduces the empty result
    // for a subdirectory root (#7644).
    let dir = unique_fixture_root("another-base-candidate-subdir")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    let sub = dir.join("sub");
    fs::create_dir_all(&sub)?;
    fs::write(sub.join("lib.txt"), "init")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "seed sub"])?;
    run_git_checked(&dir, &["branch", "base-candidate"])?;
    // The ancestor branch now differs from HEAD only outside `sub`.
    fs::write(dir.join("README"), "outside")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "outside sub"])?;
    assert!(
        another_base_candidate(&sub, None).is_none(),
        "a branch differing only outside the analysis root must not count"
    );
    // A later change inside `sub` makes the same branch a candidate.
    fs::write(sub.join("lib.txt"), "inside")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "inside sub"])?;
    assert!(
        another_base_candidate(&sub, None).is_some(),
        "a branch differing inside the analysis root must count"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_rejects_a_diff_over_the_changed_line_guard() -> std::io::Result<()> {
    // #9013: ripr must not advise `--base <branch>` when following that
    // advice would refuse with `diff_scope_oversized`. The only other
    // branch here differs by more Rust lines than the guard admits.
    let dir = unique_fixture_root("another-base-candidate-oversized")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    let big = (0..2_100)
        .map(|n| format!("fn f{n}() {{}}\n"))
        .collect::<String>();
    fs::write(dir.join("big.rs"), big)?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "big rust change"])?;
    assert_eq!(
        another_base_candidate(&dir, None),
        None,
        "a branch whose diff exceeds the changed-Rust-line guard must not be advised"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_prefers_the_smallest_analyzable_diff() -> std::io::Result<()> {
    // #9013: with several qualifying branches, ref order must not pick
    // an ancient branch over the near branch whose diff ripr can
    // actually analyze and that plausibly parents the current work.
    let dir = unique_fixture_root("another-base-candidate-nearest")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "aaa-ancient"])?;
    let big = (0..300)
        .map(|n| format!("fn g{n}() {{}}\n"))
        .collect::<String>();
    fs::write(dir.join("big.rs"), big)?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "larger change"])?;
    run_git_checked(&dir, &["branch", "zzz-near"])?;
    fs::write(dir.join("small.rs"), "fn only() {}\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "small change"])?;
    assert_eq!(
        another_base_candidate(&dir, None).as_deref(),
        Some("zzz-near"),
        "the smallest analyzable diff must win over first-in-ref-order"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn numstat_new_path_unwraps_rename_and_quote_forms() {
    assert_eq!(numstat_new_path("src/lib.rs"), "src/lib.rs");
    assert_eq!(numstat_new_path("old.rs => new.rs"), "new.rs");
    assert_eq!(
        numstat_new_path("src/{old.rs => new.rs}"),
        "src/new.rs",
        "the brace rename form must not leave a trailing brace"
    );
    assert_eq!(
        numstat_new_path("\"src/{old.rs => new.rs}\""),
        "src/new.rs",
        "quoted rename paths must still classify by destination"
    );
    assert_eq!(
        native_numstat_dest("\"venv/caf\\303\\251.py\""),
        PathBuf::from("venv/café.py"),
        "C-quoted non-ASCII numstat paths must decode before admission"
    );
    assert_eq!(
        native_numstat_dest("src/old.py => \"src/caf\\303\\251.py\""),
        PathBuf::from("src/café.py"),
        "quotePath=true rename destinations quote only the new path"
    );
}

#[test]
fn another_base_candidate_rejects_a_diff_over_the_changed_file_guard() -> std::io::Result<()> {
    // #9013: the parser refuses a diff naming more changed files than
    // RIPR_MAX_DIFF_INDEX_FILES, so such a branch is not advice either.
    let dir = unique_fixture_root("another-base-candidate-file-guard")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    for n in 0..3 {
        fs::write(dir.join(format!("f{n}.rs")), "fn x() {}\n")?;
    }
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "three files"])?;
    assert_eq!(
        another_base_candidate_with_rust_limits(&dir, None, 2_000, 2),
        None,
        "a branch whose diff exceeds the changed-file guard must not be advised"
    );
    assert_eq!(
        another_base_candidate_with_rust_limits(&dir, None, 2_000, 3).as_deref(),
        Some("ancient"),
        "the same branch is a candidate when its diff fits the guard"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_counts_renamed_rust_lines() -> std::io::Result<()> {
    // #9013: a rename-plus-edit numstat entry names both paths; the
    // changed lines belong to the Rust destination, not to no file.
    let dir = unique_fixture_root("another-base-candidate-rename")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    fs::create_dir_all(dir.join("src"))?;
    let original = (0..100)
        .map(|n| format!("fn f{n}() {{}}\n"))
        .collect::<String>();
    fs::write(dir.join("src/old.rs"), original)?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "seed"])?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    run_git_checked(&dir, &["mv", "src/old.rs", "src/new.rs"])?;
    let edited = (0..100)
        .map(|n| {
            if n < 30 {
                format!("fn f{n}() {{ /* edited */ }}\n")
            } else {
                format!("fn f{n}() {{}}\n")
            }
        })
        .collect::<String>();
    fs::write(dir.join("src/new.rs"), edited)?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "rename and edit"])?;
    assert_eq!(
        another_base_candidate_with_rust_limits(&dir, None, 10, 10_000),
        None,
        "renamed Rust lines must count toward the changed-line guard"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

fn another_base_candidate_with_rust_limits(
    root: &Path,
    git_timeout: Option<Duration>,
    rust_line_limit: usize,
    file_limit: usize,
) -> Option<String> {
    let language_config = crate::config::LanguagesConfig::default();
    another_base_candidate_with_limits(
        root,
        git_timeout,
        AnotherBaseCandidateLimits {
            rust_line_limit,
            python_line_limit: 2_000,
            typescript_line_limit: 2_000,
            file_limit,
            language_config: &language_config,
        },
    )
}

fn languages_enabling(enabled: &[LanguageId]) -> crate::config::LanguagesConfig {
    crate::config::LanguagesConfig {
        enabled: enabled.to_vec(),
        ..crate::config::LanguagesConfig::default()
    }
}

fn numbered_source_lines(prefix: &str, count: usize) -> String {
    (0..count)
        .map(|n| format!("{prefix}{n}\n"))
        .collect::<String>()
}

fn probe_with_preview_limits(
    root: &Path,
    language_config: &crate::config::LanguagesConfig,
    rust_line_limit: usize,
    python_line_limit: usize,
    typescript_line_limit: usize,
    file_limit: usize,
) -> Option<String> {
    another_base_candidate_with_limits(
        root,
        None,
        AnotherBaseCandidateLimits {
            rust_line_limit,
            python_line_limit,
            typescript_line_limit,
            file_limit,
            language_config,
        },
    )
}

#[test]
fn another_base_candidate_rejects_python_over_its_preview_budget() -> std::io::Result<()> {
    // #10821: few Rust lines must not hide an admitted Python diff that
    // the preview budget would refuse. The same ref becomes advice when
    // the explicit Python budget is raised.
    let dir = unique_fixture_root("another-base-candidate-python-budget")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
    fs::write(dir.join("app.py"), numbered_source_lines("value_", 20))?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "small rust, large python"])?;
    let python_on = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
    assert_eq!(
        probe_with_preview_limits(&dir, &python_on, 2_000, 5, 2_000, 10_000),
        None,
        "admitted Python lines over a small explicit budget must not be advised"
    );
    assert_eq!(
        probe_with_preview_limits(&dir, &python_on, 2_000, 10_000, 2_000, 10_000).as_deref(),
        Some("ancient"),
        "the same Python diff is a candidate when the budget is raised"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_counts_javascript_against_the_typescript_budget() -> std::io::Result<()> {
    // #10821: the TypeScript adapter reads the whole TS/JS family, so a
    // `.js` file consumes the TypeScript budget even when `.ts` lines
    // alone would fit.
    let dir = unique_fixture_root("another-base-candidate-js-budget")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
    fs::write(dir.join("small.ts"), "export const n = 1;\n")?;
    fs::write(dir.join("legacy.js"), numbered_source_lines("const v", 20))?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "small rust, js over ts budget"])?;
    let typescript_on = languages_enabling(&[LanguageId::Rust, LanguageId::TypeScript]);
    assert_eq!(
        probe_with_preview_limits(&dir, &typescript_on, 2_000, 2_000, 10, 10_000),
        None,
        "admitted JavaScript lines must count against the TypeScript budget"
    );
    assert_eq!(
        probe_with_preview_limits(&dir, &typescript_on, 2_000, 2_000, 10_000, 10_000).as_deref(),
        Some("ancient"),
        "the same TS/JS diff is a candidate when the TypeScript budget is raised"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_ignores_disabled_or_excluded_preview_python() -> std::io::Result<()> {
    // #10821: disabled languages and paths the preview adapter excludes
    // are not counted, so they cannot reject a ref the guards would run.
    let dir = unique_fixture_root("another-base-candidate-python-ignored")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
    fs::write(dir.join("app.py"), numbered_source_lines("value_", 20))?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "python over budget, rust only"])?;
    let rust_only = languages_enabling(&[LanguageId::Rust]);
    assert_eq!(
        probe_with_preview_limits(&dir, &rust_only, 2_000, 5, 2_000, 10_000).as_deref(),
        Some("ancient"),
        "Python lines over budget must not reject a ref when Python is disabled"
    );

    run_git_checked(&dir, &["rm", "-f", "app.py"])?;
    fs::create_dir_all(dir.join("venv"))?;
    fs::write(dir.join("venv/pkg.py"), numbered_source_lines("value_", 20))?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "excluded python path"])?;
    let python_on = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
    assert_eq!(
        probe_with_preview_limits(&dir, &python_on, 2_000, 5, 2_000, 10_000).as_deref(),
        Some("ancient"),
        "Python lines under an excluded preview path must not reject the ref"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_counts_renamed_python_lines() -> std::io::Result<()> {
    // #10821: rename-plus-edit numstat lines belong to the new path, so
    // a renamed `.py` file consumes the Python budget.
    let dir = unique_fixture_root("another-base-candidate-python-rename")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    fs::create_dir_all(dir.join("pkg"))?;
    fs::write(dir.join("pkg/old.py"), numbered_source_lines("value_", 100))?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "seed python"])?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    run_git_checked(&dir, &["mv", "pkg/old.py", "pkg/new.py"])?;
    let edited = (0..100)
        .map(|n| {
            if n < 30 {
                format!("value_{n} = {n}\n")
            } else {
                format!("value_{n}\n")
            }
        })
        .collect::<String>();
    fs::write(dir.join("pkg/new.py"), edited)?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "rename and edit python"])?;
    let python_on = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
    assert_eq!(
        probe_with_preview_limits(&dir, &python_on, 2_000, 10, 2_000, 10_000),
        None,
        "renamed Python lines must count toward the preview budget"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn another_base_candidate_counts_quoted_handwritten_preview_python() -> std::io::Result<()> {
    // #10821 Devin review: a non-ASCII handwritten_files path under an
    // excluded directory is admitted by the guards after C-quote decode.
    // The probe must use that same native identity, or it would advise
    // `--base` for a diff `ripr check` refuses as oversized.
    let dir = unique_fixture_root("another-base-candidate-quoted-handwritten")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
    fs::create_dir_all(dir.join("venv"))?;
    fs::write(
        dir.join("venv").join("café.py"),
        numbered_source_lines("value_", 20),
    )?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "quoted handwritten python"])?;
    let mut declared = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
    declared.python.handwritten_files = vec!["venv/café.py".to_string()];
    assert_eq!(
        probe_with_preview_limits(&dir, &declared, 2_000, 5, 2_000, 10_000),
        None,
        "a C-quoted handwritten Python path over budget must not be advised"
    );
    let undeclared = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
    assert_eq!(
        probe_with_preview_limits(&dir, &undeclared, 2_000, 5, 2_000, 10_000).as_deref(),
        Some("ancient"),
        "the same excluded path without a handwritten declaration must not count"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn another_base_candidate_yields_no_advice_for_an_invalid_preview_budget() -> std::io::Result<()> {
    // #10821: the same fail-closed rule as the Rust limit (#9013): an
    // unreadable preview budget must not become advice. Forced through
    // the shared lookup so the test does not mutate process env.
    // Requires `lang-python`: `load_for_root` refuses
    // `enabled = ["python"]` in a rust-only binary, so the public
    // entry cannot enable the preview budget that this case invalidates.
    let dir = unique_fixture_root("another-base-candidate-invalid-python-budget")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "ancient"])?;
    fs::write(
        dir.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\", \"python\"]\n",
    )?;
    fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
    fs::write(dir.join("app.py"), "value = 1\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "python enabled, small diff"])?;
    let invalid = crate::analysis::language::with_forced_diff_limit_env(
        &[(
            crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
            "not-a-number",
        )],
        || another_base_candidate(&dir, None),
    );
    assert_eq!(
        invalid, None,
        "an invalid enabled Python budget must yield no --base advice"
    );
    assert_eq!(
        another_base_candidate(&dir, None).as_deref(),
        Some("ancient"),
        "the same ref is a candidate when the preview budget is readable"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_loader_carries_the_revisions_it_already_resolved() -> std::io::Result<()> {
    let dir = unique_fixture_root("worktree-loaded-revisions")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    // A second commit makes `HEAD~1` a resolvable explicit base.
    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;

    let loaded = load_worktree_diff_with_effective_base_core(&dir, Some("HEAD~1"), None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;

    assert_eq!(loaded.effective_base.as_deref(), Some("HEAD~1"));
    let expected_base = run_git_checked(
        &dir,
        &["rev-parse", "--verify", "--quiet", "HEAD~1^{commit}"],
    )?;
    assert_eq!(
        loaded.resolved_base_commit.as_deref(),
        Some(expected_base.as_str()),
        "the loader must keep the commit id its own base verification produced; dropping              it would silently fall back to a second identical probe (#7716)"
    );
    // Linear history: the diff origin IS the base tip, and it must be
    // the carried value, not a fresh derivation.
    assert_eq!(
        loaded.merge_base_origin.as_deref(),
        Some(expected_base.as_str()),
        "the worktree origin (the merge base the diff actually starts from) must be              carried for the analyzed-revisions naming (#7716)"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_origin_cache_serves_the_second_save_after_one_probe() -> std::io::Result<()> {
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-hit")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "base"])?;
    fs::write(dir.join("README"), "edited in the worktree\n")?;

    let first = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(first.effective_base.as_deref(), Some("base"));
    assert!(!first.text.is_empty(), "the worktree edit must appear");

    let hits_before = worktree_origin_cache_hits(&dir, Some("base"));
    let second = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(
        second.text, first.text,
        "a cache hit must serve the same diff input"
    );
    assert_eq!(
        second.effective_base.as_deref(),
        Some("base"),
        "a cache hit must carry the same effective base"
    );
    assert_eq!(
        second.merge_base_origin, first.merge_base_origin,
        "a cache hit must carry the same diff origin"
    );
    assert_eq!(
        worktree_origin_cache_hits(&dir, Some("base")),
        hits_before + 1,
        "the second save must be served from the validated origin cache"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_origin_cache_misses_when_head_advances() -> std::io::Result<()> {
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-head-move")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "base"])?;
    fs::write(dir.join("README"), "uncommitted edit\n")?;

    let first = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert!(!first.text.is_empty(), "the worktree edit must appear");

    // HEAD advances (the previous worktree change commits); the cached
    // origin was validated against the old HEAD and must not serve.
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;

    let hits_before = worktree_origin_cache_hits(&dir, Some("base"));
    let second = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert!(
        second.text.contains("uncommitted edit"),
        "the committed change still diffs against the unchanged origin; got: {}",
        second.text
    );
    assert_eq!(
        worktree_origin_cache_hits(&dir, Some("base")),
        hits_before,
        "a HEAD move must miss the cache and re-resolve"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_origin_cache_misses_when_the_base_ref_moves() -> std::io::Result<()> {
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-base-move")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "base"])?;
    // A second commit advances HEAD past the base tip, so the base ref
    // has somewhere to move.
    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;

    let first = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    let first_origin = first.merge_base_origin.clone();

    // Move the base ref forward: the identity probe must see the new
    // base commit and refuse the stale entry.
    run_git_checked(&dir, &["branch", "-f", "base", "HEAD"])?;

    let hits_before = worktree_origin_cache_hits(&dir, Some("base"));
    let second = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, Some("base")),
        hits_before,
        "a base-ref move must miss the cache and re-resolve"
    );
    assert_ne!(
        second.merge_base_origin, first_origin,
        "moving the base ref to HEAD moves the merge-base origin"
    );
    let expected_origin = run_git_checked(&dir, &["merge-base", "base", "HEAD"])?;
    assert_eq!(
        second.merge_base_origin.as_deref(),
        Some(expected_origin.as_str()),
        "the re-resolved origin must match a fresh merge-base"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_origin_cache_serves_a_default_base_load_until_the_selection_changes()
-> std::io::Result<()> {
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-default-base")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "base"])?;
    fs::write(dir.join("README"), "edited in the worktree\n")?;

    // No explicit base: `main` is the resolved default base in this repo
    // (no origin/* refs exist here).
    let first = load_worktree_diff_with_effective_base_core(&dir, None, None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(first.effective_base.as_deref(), Some("main"));
    assert!(!first.text.is_empty(), "the worktree edit must appear");

    // The selection is unchanged: the second save is served from the
    // re-validated selection (name + commit + HEAD), one for-each-ref and
    // one rev-parse instead of the five-spawn full resolution (#10095).
    let hits_before = worktree_origin_cache_hits(&dir, None);
    let second = load_worktree_diff_with_effective_base_core(&dir, None, None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(second.text, first.text);
    assert_eq!(
        worktree_origin_cache_hits(&dir, None),
        hits_before + 1,
        "an unchanged default-base selection must be served from the cache"
    );

    // A higher-priority candidate APPEARS mid-session pointing at another
    // commit. The identity-pair form could not see this (the cached ref
    // kept its sha); the selection re-derivation must miss and re-resolve.
    let base_tip = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "base"])?;
    run_git_checked(
        &dir,
        &["update-ref", "refs/remotes/origin/main", base_tip.as_str()],
    )?;
    let hits_before = worktree_origin_cache_hits(&dir, None);
    let third = load_worktree_diff_with_effective_base_core(&dir, None, None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, None),
        hits_before,
        "a new higher-priority candidate ref must miss the cache even though no cached \
             ref moved (#10095)"
    );
    assert_eq!(
        third.effective_base.as_deref(),
        Some("origin/main"),
        "the re-resolution must follow the new selection"
    );
    let expected_origin = run_git_checked(&dir, &["merge-base", "origin/main", "HEAD"])?;
    assert_eq!(
        third.merge_base_origin.as_deref(),
        Some(expected_origin.as_str()),
        "the re-resolved origin must match a fresh merge-base of the new selection"
    );

    // The selection is stable again under the new name: the next save
    // hits, proving the re-stored entry validates on the selection.
    let hits_before = worktree_origin_cache_hits(&dir, None);
    let fourth = load_worktree_diff_with_effective_base_core(&dir, None, None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(fourth.effective_base.as_deref(), Some("origin/main"));
    assert_eq!(
        worktree_origin_cache_hits(&dir, None),
        hits_before + 1,
        "a stable selection under the new name must be served from the cache"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

/// Without `--base`, the cached origin serves only while `HEAD`, the base
/// commit and the selected name all match, whether `ripr.toml` names the base
/// or ripr selects one.
#[test]
fn worktree_origin_cache_without_base_argument_misses_after_each_move() -> std::io::Result<()> {
    let _cache_test_guard = worktree_origin_cache_test_lock();
    for configured in [false, true] {
        let dir = unique_fixture_root("worktree-origin-cache-moves")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(&dir, &["branch", "spare"])?;
        run_git_checked(&dir, &["checkout", "-b", "topic"])?;
        if configured {
            fs::write(dir.join("ripr.toml"), "[analysis]\nbase_ref = \"main\"\n")?;
        }
        let load = || -> std::io::Result<(LoadedDiff, bool)> {
            let before = worktree_origin_cache_hits(&dir, None);
            let loaded = load_worktree_diff_with_effective_base_core(&dir, None, None)
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            Ok((loaded, worktree_origin_cache_hits(&dir, None) != before))
        };
        let commit = |text: &str| -> std::io::Result<()> {
            fs::write(dir.join("README"), text)?;
            run_git_checked(&dir, &["add", "README"])?;
            run_git_checked(&dir, &["commit", "-m", text]).map(|_| ())
        };
        commit("first")?;
        assert_eq!(load()?.0.effective_base.as_deref(), Some("main"));
        assert!(load()?.1, "configured={configured}: nothing moved");

        commit("second")?;
        assert!(!load()?.1, "configured={configured}: HEAD moved");
        assert!(load()?.1, "configured={configured}: nothing moved again");

        run_git_checked(&dir, &["branch", "-f", "main", "HEAD~1"])?;
        let (moved, hit) = load()?;
        assert!(!hit, "configured={configured}: the base moved");
        let origin = run_git_checked(&dir, &["merge-base", "main", "HEAD"])?;
        assert_eq!(moved.merge_base_origin.as_deref(), Some(origin.as_str()));

        if configured {
            run_git_checked(&dir, &["branch", "-f", "spare", "main"])?;
            fs::write(dir.join("ripr.toml"), "[analysis]\nbase_ref = \"spare\"\n")?;
            let (renamed, hit) = load()?;
            assert!(!hit, "another configured base at the same commit");
            assert_eq!(renamed.effective_base.as_deref(), Some("spare"));
        }
        ignore_remove_dir_all(&dir);
    }
    Ok(())
}

#[test]
fn worktree_origin_cache_default_base_honors_the_origin_head_symref() -> std::io::Result<()> {
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-origin-head")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "base"])?;
    // Advance HEAD past `base` so the selected commits are distinct.
    fs::write(dir.join("SECOND"), "second\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;
    // A remote-tracking master at `base` plus an `origin/HEAD` symref
    // pointing at it: step 1 of `resolve_default_base` selects
    // `origin/master` even though `main` exists locally.
    run_git_checked(
        &dir,
        &[
            "update-ref",
            "refs/remotes/origin/master",
            run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "base"])?.as_str(),
        ],
    )?;
    run_git_checked(
        &dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/master",
        ],
    )?;
    fs::write(dir.join("README"), "edited in the worktree\n")?;

    let first = load_worktree_diff_with_effective_base_core(&dir, None, None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(
        first.effective_base.as_deref(),
        Some("origin/master"),
        "the origin/HEAD symref target wins over local main"
    );

    // Same selection: served from cache.
    let hits_before = worktree_origin_cache_hits(&dir, None);
    load_worktree_diff_with_effective_base_core(&dir, None, None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, None),
        hits_before + 1,
        "an unchanged symref selection must be served from the cache"
    );

    // Retarget the symref at a new branch that appears at the HEAD
    // commit: the selection name changes, so the cache must miss.
    run_git_checked(
        &dir,
        &[
            "update-ref",
            "refs/remotes/origin/other",
            run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?.as_str(),
        ],
    )?;
    run_git_checked(
        &dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/other",
        ],
    )?;
    let hits_before = worktree_origin_cache_hits(&dir, None);
    let third = load_worktree_diff_with_effective_base_core(&dir, None, None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, None),
        hits_before,
        "retargeting origin/HEAD moves the selection; the cache must miss"
    );
    assert_eq!(third.effective_base.as_deref(), Some("origin/other"));
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_origin_cache_hits_are_attributed_to_the_cache_slot() -> std::io::Result<()> {
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let first_dir = unique_fixture_root("worktree-origin-cache-slot-first")?;
    let second_dir = unique_fixture_root("worktree-origin-cache-slot-second")?;
    for dir in [&first_dir, &second_dir] {
        ignore_remove_dir_all(dir);
        init_git_repo(dir, "main")?;
        run_git_checked(dir, &["branch", "base"])?;
        fs::write(dir.join("README"), "edited in the worktree\n")?;
    }

    // Both roots miss on the first load and are served from the validated
    // cache on the second.
    for dir in [&first_dir, &second_dir] {
        load_worktree_diff_with_effective_base_core(dir, Some("base"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
    }
    for dir in [&first_dir, &second_dir] {
        load_worktree_diff_with_effective_base_core(dir, Some("base"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
    }
    assert_eq!(
        worktree_origin_cache_hits(&first_dir, Some("base")),
        1,
        "the first root has one verified serve of its own"
    );
    assert_eq!(
        worktree_origin_cache_hits(&second_dir, Some("base")),
        1,
        "the second root has one verified serve of its own"
    );

    // A further verified serve on the second root must not move the number
    // the first root reports. A process-global total reads two for the first
    // root here, because it counts the second root's serve as well.
    load_worktree_diff_with_effective_base_core(&second_dir, Some("base"), None)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    assert_eq!(
        worktree_origin_cache_hits(&first_dir, Some("base")),
        1,
        "a verified serve on another root must not move this root's hit count"
    );
    assert_eq!(
        worktree_origin_cache_hits(&second_dir, Some("base")),
        2,
        "the second root's own verified serves are counted for that root"
    );
    ignore_remove_dir_all(&first_dir);
    ignore_remove_dir_all(&second_dir);
    Ok(())
}

/// One worktree load through the origin cache, as a test `io::Result`.
fn load_worktree_for_cache_test(dir: &Path, base: Option<&str>) -> std::io::Result<LoadedDiff> {
    load_worktree_diff_with_effective_base_core(dir, base, None)
        .map_err(|error| std::io::Error::other(error.to_string()))
}

#[test]
fn worktree_origin_cache_misses_when_a_branch_switch_changes_head() -> std::io::Result<()> {
    // #10083: a branch switch that lands on another commit must re-resolve.
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-branch-switch")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "earlier"])?;
    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;
    run_git_checked(&dir, &["branch", "base"])?;
    let earlier_tip = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "earlier"])?;
    let base_tip = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "base"])?;
    assert_ne!(earlier_tip, base_tip, "the two branches must differ");

    let first = load_worktree_for_cache_test(&dir, Some("base"))?;
    assert_eq!(
        first.merge_base_origin.as_deref(),
        Some(base_tip.as_str()),
        "on `main` the origin is the base tip"
    );

    run_git_checked(&dir, &["checkout", "--quiet", "earlier"])?;

    let hits_before = worktree_origin_cache_hits(&dir, Some("base"));
    let second = load_worktree_for_cache_test(&dir, Some("base"))?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, Some("base")),
        hits_before,
        "a branch switch to another commit must miss the cache"
    );
    assert_eq!(
        second.merge_base_origin.as_deref(),
        Some(earlier_tip.as_str()),
        "the re-resolved origin must follow the branch now checked out"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_origin_cache_serves_a_branch_switch_at_the_same_commit() -> std::io::Result<()> {
    // #10083: the entry is validated on commit ids, not on the branch name.
    // Two branches at one commit have the same merge base with `base`, so
    // serving the entry is correct; the test binds that to a fresh merge-base.
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-same-commit-switch")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "base"])?;
    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;
    run_git_checked(&dir, &["branch", "twin"])?;

    let first = load_worktree_for_cache_test(&dir, Some("base"))?;

    run_git_checked(&dir, &["checkout", "--quiet", "twin"])?;
    assert_eq!(
        run_git_checked(&dir, &["rev-parse", "--abbrev-ref", "HEAD"])?,
        "twin",
        "the fixture must have switched branches"
    );

    let hits_before = worktree_origin_cache_hits(&dir, Some("base"));
    let second = load_worktree_for_cache_test(&dir, Some("base"))?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, Some("base")),
        hits_before + 1,
        "a switch to a branch at the same commit keeps both verified commit ids"
    );
    let expected_origin = run_git_checked(&dir, &["merge-base", "base", "HEAD"])?;
    assert_eq!(
        second.merge_base_origin.as_deref(),
        Some(expected_origin.as_str()),
        "the served origin must equal a fresh merge-base on the new branch"
    );
    assert_eq!(second.merge_base_origin, first.merge_base_origin);
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_origin_cache_misses_when_the_configured_base_is_edited() -> std::io::Result<()> {
    // #10083: `analysis.base_ref` in ripr.toml is the configured base of a
    // default-base load (#17771). Editing it must miss even though HEAD and
    // both refs kept their commits.
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-configured-base-edit")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "one"])?;
    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;
    run_git_checked(&dir, &["branch", "two"])?;
    let one_tip = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "one"])?;
    let two_tip = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "two"])?;
    assert_ne!(one_tip, two_tip, "the two configured bases must differ");
    let config = dir.join("ripr.toml");

    fs::write(&config, "[analysis]\nbase_ref = \"one\"\n")?;
    let first = load_worktree_for_cache_test(&dir, None)?;
    assert_eq!(first.effective_base.as_deref(), Some("one"));
    assert_eq!(first.merge_base_origin.as_deref(), Some(one_tip.as_str()));

    // Control: with the file unchanged the entry is served, so the misses
    // below are caused by the edits and not by a load that never caches.
    let hits_before = worktree_origin_cache_hits(&dir, None);
    let repeated = load_worktree_for_cache_test(&dir, None)?;
    assert_eq!(repeated.effective_base.as_deref(), Some("one"));
    assert_eq!(
        worktree_origin_cache_hits(&dir, None),
        hits_before + 1,
        "an unchanged configured base must be served from the cache"
    );

    fs::write(&config, "[analysis]\nbase_ref = \"two\"\n")?;
    let hits_before = worktree_origin_cache_hits(&dir, None);
    let edited = load_worktree_for_cache_test(&dir, None)?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, None),
        hits_before,
        "an edited configured base must miss the cache"
    );
    assert_eq!(edited.effective_base.as_deref(), Some("two"));
    assert_eq!(edited.merge_base_origin.as_deref(), Some(two_tip.as_str()));

    // A ripr.toml that cannot be parsed is refused by the full path; the
    // entry stored for `two` a moment ago must not answer in its place.
    fs::write(&config, "[analysis\n")?;
    let hits_before = worktree_origin_cache_hits(&dir, None);
    let refused = load_worktree_diff_with_effective_base_core(&dir, None, None);
    assert!(
        refused.is_err(),
        "an invalid ripr.toml must be refused, not answered from the cache"
    );
    assert_eq!(worktree_origin_cache_hits(&dir, None), hits_before);

    // Removing the file returns the load to the automatic search.
    fs::remove_file(&config)?;
    let hits_before = worktree_origin_cache_hits(&dir, None);
    let automatic = load_worktree_for_cache_test(&dir, None)?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, None),
        hits_before,
        "a removed configured base must miss the cache"
    );
    assert_eq!(automatic.effective_base.as_deref(), Some("main"));
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_origin_cache_is_not_served_after_the_base_ref_is_deleted() -> std::io::Result<()> {
    // #10083: a failed validation probe must fall through to the full path,
    // which reports the missing base, and the stale entry must not come back
    // when a ref of the same name reappears at another commit.
    let _cache_test_guard = worktree_origin_cache_test_lock();
    let dir = unique_fixture_root("worktree-origin-cache-base-deleted")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["branch", "base"])?;
    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;

    let first = load_worktree_for_cache_test(&dir, Some("base"))?;
    let first_origin = first.merge_base_origin.clone();
    assert!(
        first_origin.is_some(),
        "the first load must resolve an origin"
    );

    run_git_checked(&dir, &["branch", "-D", "base"])?;
    let hits_before = worktree_origin_cache_hits(&dir, Some("base"));
    let missing = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None);
    assert!(
        missing.is_err(),
        "a deleted base ref must be reported, not answered from the cache"
    );
    assert_eq!(worktree_origin_cache_hits(&dir, Some("base")), hits_before);

    run_git_checked(&dir, &["branch", "base", "HEAD"])?;
    let hits_before = worktree_origin_cache_hits(&dir, Some("base"));
    let recreated = load_worktree_for_cache_test(&dir, Some("base"))?;
    assert_eq!(
        worktree_origin_cache_hits(&dir, Some("base")),
        hits_before,
        "a base ref recreated at another commit must miss the cache"
    );
    assert_ne!(recreated.merge_base_origin, first_origin);
    let expected_origin = run_git_checked(&dir, &["merge-base", "base", "HEAD"])?;
    assert_eq!(
        recreated.merge_base_origin.as_deref(),
        Some(expected_origin.as_str())
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn resolve_analyzed_revisions_prefers_the_loader_ids_over_fresh_probes() -> std::io::Result<()> {
    let dir = unique_fixture_root("revisions-prefer-loaded")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    let real_head = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?;

    // Fabricated loaded ids must win over what a fresh probe of this
    // repository would return: the naming names the diff's own inputs,
    // not a re-derivation that could diverge from them (#7716).
    let fabricated_base = "000000000000000000000000000000000000000a";
    let fabricated_merge_base = "000000000000000000000000000000000000000b";
    let revisions = resolve_analyzed_revisions(
        &dir,
        "HEAD~1",
        true,
        None,
        Some(fabricated_base),
        Some(fabricated_merge_base),
        None,
    );
    assert_eq!(revisions.base_commit.as_deref(), Some(fabricated_base));
    assert_eq!(
        revisions.merge_base_commit.as_deref(),
        Some(fabricated_merge_base)
    );
    // Without a loaded head id, `HEAD` still resolves fresh.
    assert_eq!(revisions.head_commit.as_deref(), Some(real_head.as_str()));

    let loaded_head = "1111111111111111111111111111111111111111";
    let with_loaded_head = resolve_analyzed_revisions(
        &dir,
        "HEAD~1",
        false,
        None,
        Some(fabricated_base),
        None,
        Some(loaded_head),
    );
    assert_eq!(with_loaded_head.head_commit.as_deref(), Some(loaded_head));

    // An empty loaded value is unusable and falls back to the probe.
    let fallback = resolve_analyzed_revisions(&dir, "HEAD", true, None, Some(""), None, None);
    assert_eq!(fallback.base_commit.as_deref(), Some(real_head.as_str()));
    // And the naming contract survives the fallback path too: on linear
    // history the merge base equals the base tip, so the field stays
    // absent rather than repeating the base commit.
    assert_eq!(fallback.merge_base_commit, None);
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn resolve_effective_base_core_types_an_unresolvable_base_structurally() -> std::io::Result<()> {
    use crate::core_error::CheckFailureKind;
    let dir = unique_fixture_root("resolve-base-typed")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let typed = resolve_effective_base_core(&dir, Some("definitely-not-a-real-ref"), None);
    let Err(typed) = typed else {
        ignore_remove_dir_all(&dir);
        return Err(std::io::Error::other("a missing base must fail"));
    };
    assert_eq!(
        typed.check_failure_kind(),
        Some(CheckFailureKind::BaseUnresolvable),
        "{typed}"
    );
    assert!(
        typed.to_string().contains("does not resolve to a commit"),
        "{typed}"
    );
    // The String wrapper is a pure Display projection of the same error.
    let legacy = resolve_effective_base(&dir, Some("definitely-not-a-real-ref"), None);
    let Err(legacy) = legacy else {
        ignore_remove_dir_all(&dir);
        return Err(std::io::Error::other("a missing base must fail"));
    };
    assert_eq!(legacy, typed.to_string());

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn resolve_effective_base_core_types_a_non_repository_root_structurally() -> std::io::Result<()> {
    use crate::core_error::CheckFailureKind;
    // A bare repository: `--is-inside-work-tree` prints `false` no
    // matter where the temp directory lives (a plain temp dir sits
    // inside this checkout, hence inside a work tree).
    let dir = unique_fixture_root("resolve-base-typed-non-repo")?;
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    run_git_checked(&dir, &["init", "--bare", "--quiet", "."])?;

    // Explicit base outside a work tree: the root verdict, not the ref.
    let Err(explicit) = resolve_effective_base_core(&dir, Some("definitely-not-a-real-ref"), None)
    else {
        ignore_remove_dir_all(&dir);
        return Err(std::io::Error::other(
            "a base outside a repository must fail",
        ));
    };
    assert_eq!(
        explicit.check_failure_kind(),
        Some(CheckFailureKind::RepositoryRootUnusable),
        "{explicit}"
    );
    // Omitted base outside a work tree: same root verdict.
    let Err(default) = resolve_effective_base_core(&dir, None, None) else {
        ignore_remove_dir_all(&dir);
        return Err(std::io::Error::other(
            "a default base outside a work tree must fail",
        ));
    };
    assert_eq!(
        default.check_failure_kind(),
        Some(CheckFailureKind::RepositoryRootUnusable),
        "{default}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn core_error_for_git_root_probe_matches_the_legacy_messages() {
    use crate::core_error::CheckFailureKind;
    let root = Path::new("/repo");
    let default_error = "could not resolve a default base".to_string();
    let probes = [
        GitRootProbe::NotAWorkTree,
        GitRootProbe::GitNotFoundOnPath,
        GitRootProbe::DubiousOwnership("dubious ownership repair".to_string()),
        GitRootProbe::Unreadable("unreadable repair".to_string()),
        GitRootProbe::TimedOut {
            operation: "git rev-parse".to_string(),
            timeout_ms: 1_000,
            spawned: true,
        },
        GitRootProbe::Unanswered,
    ];
    for probe in probes {
        let label = format!("{probe:?}");
        let (for_legacy, for_typed, expected_kind, expected_timeout) = match probe {
            GitRootProbe::NotAWorkTree => (
                GitRootProbe::NotAWorkTree,
                GitRootProbe::NotAWorkTree,
                Some(CheckFailureKind::RepositoryRootUnusable),
                false,
            ),
            GitRootProbe::GitNotFoundOnPath => (
                GitRootProbe::GitNotFoundOnPath,
                GitRootProbe::GitNotFoundOnPath,
                None,
                false,
            ),
            GitRootProbe::DubiousOwnership(message) => (
                GitRootProbe::DubiousOwnership(message.clone()),
                GitRootProbe::DubiousOwnership(message),
                Some(CheckFailureKind::RepositoryRootUnusable),
                false,
            ),
            GitRootProbe::Unreadable(message) => (
                GitRootProbe::Unreadable(message.clone()),
                GitRootProbe::Unreadable(message),
                Some(CheckFailureKind::RepositoryRootUnusable),
                false,
            ),
            GitRootProbe::TimedOut {
                operation,
                timeout_ms,
                spawned,
            } => (
                GitRootProbe::TimedOut {
                    operation: operation.clone(),
                    timeout_ms,
                    spawned,
                },
                GitRootProbe::TimedOut {
                    operation,
                    timeout_ms,
                    spawned,
                },
                None,
                true,
            ),
            GitRootProbe::Unanswered => (
                GitRootProbe::Unanswered,
                GitRootProbe::Unanswered,
                Some(CheckFailureKind::BaseUnresolvable),
                false,
            ),
        };
        let legacy =
            message_for_git_root_probe(for_legacy, root).unwrap_or_else(|| default_error.clone());
        let typed = core_error_for_git_root_probe(for_typed, root, default_error.clone());
        assert_eq!(typed.to_string(), legacy, "{label}");
        assert_eq!(typed.check_failure_kind(), expected_kind, "{label}");
        assert_eq!(
            typed.is_git_invocation_timeout(),
            expected_timeout,
            "{label}"
        );
    }
}

#[test]
fn resolve_default_base_uses_origin_master_when_symbolic_ref_points_there() -> std::io::Result<()> {
    // Simulates a repo whose remote default branch is "master" (not "main").
    // We create a local repo, then set refs/remotes/origin/HEAD to point at
    // refs/remotes/origin/master, and create that ref.
    let dir = unique_fixture_root("resolve-base-origin-master")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    // Create the remote-tracking ref manually (simulates a fetched remote).
    Command::new("git")
        .args(["update-ref", "refs/remotes/origin/master", "HEAD"])
        .current_dir(&dir)
        .output()?;
    Command::new("git")
        .args([
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/master",
        ])
        .current_dir(&dir)
        .output()?;

    let result = resolve_default_base(&dir, None);
    assert_eq!(
        result.as_deref(),
        Ok("origin/master"),
        "expected origin/master resolution via symbolic-ref"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn load_diff_with_effective_base_reports_the_base_the_loader_used() -> std::io::Result<()> {
    // #3940: the loader is the single authority for which base produced
    // the diff — explicit, resolved default, or none for diff files.
    let dir = unique_fixture_root("effective-base-reporting")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["update-ref", "refs/remotes/origin/master", "HEAD"])?;
    run_git_checked(
        &dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/master",
        ],
    )?;

    let resolved =
        load_diff_with_effective_base(&dir, None, None, None).map_err(std::io::Error::other)?;
    assert_eq!(
        resolved.effective_base.as_deref(),
        Some("origin/master"),
        "a scope-less load must report the resolved default base"
    );
    let explicit = load_diff_with_effective_base(&dir, Some("master"), None, None)
        .map_err(std::io::Error::other)?;
    assert_eq!(
        explicit.effective_base.as_deref(),
        Some("master"),
        "an explicit base must be reported as-is"
    );

    let diff_file = dir.join("change.diff");
    fs::write(&diff_file, "diff --git a/x b/x\n")?;
    let from_file = load_diff_with_effective_base(&dir, Some("master"), Some(&diff_file), None)
        .map_err(std::io::Error::other)?;
    assert_eq!(
        from_file.effective_base, None,
        "a diff file ignores base, so none is reported"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn resolve_default_base_uses_local_main_when_no_remote() -> std::io::Result<()> {
    // Simulates a fresh git init with no remote; local branch is "main".
    let dir = unique_fixture_root("resolve-base-local-main")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    // Confirm no remote refs exist.
    let refs_remote = dir.join(".git").join("refs").join("remotes");
    ignore_remove_dir_all(&refs_remote);
    let result = resolve_default_base(&dir, None);
    assert_eq!(
        result.as_deref(),
        Ok("main"),
        "expected local main fallback when no remote"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn option_shaped_base_never_reaches_git_diff() -> std::io::Result<()> {
    let dir = unique_fixture_root("option-shaped-base")?;
    init_git_repo(&dir, "main")?;
    fs::write(dir.join("lib.rs"), "fn a() {}\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-q", "-m", "init"])?;
    let planted = dir.join("planted");
    let base = format!("--output={}", planted.display());
    // The sink: `git diff --output=<path>...HEAD` would create the file.
    let sink = run_git_diff_bytes(&dir, &format!("{base}...HEAD"), &[], "0", None, None);
    // The LSP settings path and the CLI path both refuse it before git.
    let resolved = resolve_effective_base(&dir, Some(&base), None);
    let identity = resolve_base_commit(&dir, Some(&base), None);
    let planted_exists = planted.exists() || dir.join("planted...HEAD").exists();
    ignore_remove_dir_all(&dir);
    assert!(sink.is_err(), "an option-shaped range must be refused");
    assert!(!planted_exists, "git diff must not write an --output file");
    let err = resolved.expect_err("an option-shaped base must be refused");
    assert!(err.contains("starts with `-`"), "{err}");
    // The bad value came from `--base` (or the LSP setting), so the advice
    // must not answer it with the same flag (#15338).
    assert!(!err.contains("--base <ref>"), "{err}");
    assert!(identity.is_none());
    Ok(())
}

#[test]
fn resolve_default_base_returns_named_error_when_nothing_resolves() -> std::io::Result<()> {
    // Simulates a bare repo with no commits and no remote refs. We create
    // a temp dir, run git init, but do NOT create any commits or refs.
    let dir = unique_fixture_root("resolve-base-no-base")?;
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Command::new("git").arg("init").current_dir(&dir).output()?;
    Command::new("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(&dir)
        .output()?;
    Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(&dir)
        .output()?;
    // No commit, no remote refs, no branches — nothing resolves.

    let result = resolve_default_base(&dir, None);
    let err = result.expect_err("expected a named error when no base resolves");
    assert!(
        err.contains("could not resolve a default base"),
        "expected named actionable message, got: {err}"
    );
    assert!(
        err.contains("--base <ref>"),
        "expected --base guidance in message, got: {err}"
    );
    assert!(
        err.contains("ripr pilot --root ."),
        "expected pilot guidance in message, got: {err}"
    );
    assert!(
        err.contains("no commits yet"),
        "an unborn HEAD must be named as the cause, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn default_base_failure_names_set_head_only_when_origin_lacks_a_head_pointer() -> std::io::Result<()>
{
    // `git remote add` (and, before Git 2.48 or with
    // `followRemoteHEAD=never`, a later `git fetch`) leaves no
    // `origin/HEAD`, so a bare check (a pre-commit hook) cannot resolve a
    // base. The literal fix is `git fetch origin` then
    // `git remote set-head origin --auto`.
    let dir = unique_fixture_root("resolve-base-origin-no-head")?;
    init_git_repo(&dir, "trunk")?;
    // Control: no `origin` remote, so the advice cannot apply.
    let err = resolve_default_base(&dir, None).expect_err("no default candidate");
    assert!(
        !err.contains("set-head"),
        "no origin remote must not get set-head advice, got: {err}"
    );

    // A bare copy taken while on `trunk` keeps the remote's own HEAD on
    // `trunk`; pointing `origin` at `dir` itself would make
    // `set-head --auto` follow the later feature checkout.
    let remote_dir = unique_fixture_path("resolve-base-origin-no-head-remote");
    let remote = remote_dir.to_string_lossy().to_string();
    run_git_checked(&dir, &["clone", "-q", "--bare", ".", remote.as_str()])?;
    run_git_checked(&dir, &["remote", "add", "origin", remote.as_str()])?;
    // Git 2.48+ defaults to creating `origin/HEAD` on fetch; pin the
    // older behavior so the fixture keeps the missing pointer on every
    // host Git (older Git ignores the key).
    run_git_checked(&dir, &["config", "remote.origin.followRemoteHEAD", "never"])?;
    run_git_checked(&dir, &["checkout", "-q", "-b", "feature/discount"])?;
    // Not yet fetched: `set-head --auto` alone would be refused because
    // `origin/trunk` does not exist, so the fetch must be named first.
    let err = resolve_default_base(&dir, None).expect_err("origin/HEAD is absent");
    assert!(
        err.contains("`git fetch origin` followed by `git remote set-head origin --auto`"),
        "an origin without origin/HEAD must name the literal fix, got: {err}"
    );
    assert!(
        err.contains("`--base trunk`"),
        "the --base example must remain, got: {err}"
    );

    // Following the named steps in order makes the default base resolve.
    run_git_checked(&dir, &["fetch", "-q", "origin"])?;
    let err = resolve_default_base(&dir, None).expect_err("fetch alone writes no pointer");
    assert!(err.contains("git remote set-head origin --auto"), "{err}");
    run_git_checked(&dir, &["remote", "set-head", "origin", "--auto"])?;
    assert_eq!(
        resolve_default_base(&dir, None).as_deref(),
        Ok("origin/trunk"),
        "the named commands must make the default base resolve"
    );
    ignore_remove_dir_all(&dir);
    ignore_remove_dir_all(&remote_dir);
    Ok(())
}

#[test]
fn default_base_failure_names_the_branches_that_would_work() -> std::io::Result<()> {
    // A `trunk`-default repository with no remote matches none of the
    // fixed candidates. The failure must name the branch to pass, and a
    // lone branch must say there is nothing separate to compare.
    let dir = unique_fixture_root("resolve-base-trunk")?;
    init_git_repo(&dir, "trunk")?;
    let err = resolve_default_base(&dir, None).expect_err("trunk is not a default candidate");
    assert!(
        err.contains("`trunk` is the only branch"),
        "a single-branch repository must say so, got: {err}"
    );
    assert!(
        !err.contains("--base HEAD~1"),
        "the initial commit has no parent to diff against, got: {err}"
    );
    assert!(
        err.contains("--base HEAD --worktree"),
        "the worktree recovery must remain when HEAD~1 is unavailable, got: {err}"
    );
    assert!(
        resolve_effective_base(&dir, Some("HEAD~1"), None).is_err(),
        "pasting `--base HEAD~1` must fail on a one-commit repository"
    );
    assert!(
        load_worktree_diff(&dir, Some("HEAD"), None).is_ok(),
        "pasting `--base HEAD --worktree` must succeed on a one-commit repository"
    );

    fs::write(dir.join("README"), "second")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "second"])?;
    let err = resolve_default_base(&dir, None).expect_err("trunk is not a default candidate");
    assert!(
        err.contains("`trunk` is the only branch") && err.contains("--base HEAD~1"),
        "a second commit enables the parent-base suggestion, got: {err}"
    );
    assert!(
        load_diff(&dir, Some("HEAD~1"), None, None).is_ok(),
        "pasting `--base HEAD~1` must succeed once a parent commit exists"
    );

    run_git_checked(&dir, &["checkout", "-b", "feature/discount"])?;
    let err = resolve_default_base(&dir, None).expect_err("still no default candidate");
    assert!(
        err.contains("Other branches here: `trunk`") && err.contains("`--base trunk`"),
        "the failure must name the base that would work, got: {err}"
    );
    assert!(
        !err.contains("`feature/discount`"),
        "the current branch is never offered as its own base, got: {err}"
    );

    // Unrelated refs that sort first must not hide the related base.
    let tree = run_git_checked(&dir, &["rev-parse", "HEAD^{tree}"])?;
    let island_names = (0..9).map(|n| format!("a-island-{n}")).collect::<Vec<_>>();
    for name in &island_names {
        let sha = run_git_checked(&dir, &["commit-tree", &tree, "-m", name])?;
        run_git_checked(&dir, &["branch", "-q", name, &sha])?;
    }
    let err = resolve_default_base(&dir, None).expect_err("still no default candidate");
    assert!(
        err.contains("`--base trunk`") && !err.contains("a-island-0`;"),
        "a related branch past many unrelated refs must still be offered, got: {err}"
    );
    for name in &island_names {
        run_git_checked(&dir, &["branch", "-q", "-D", name])?;
    }

    // An orphan branch shares no history with HEAD: `--base orphan`
    // would fail on the missing merge base, so it is never offered.
    run_git_checked(&dir, &["checkout", "-q", "--orphan", "orphan"])?;
    run_git_checked(&dir, &["commit", "-q", "-m", "orphan root"])?;
    run_git_checked(&dir, &["branch", "-q", "-D", "trunk", "feature/discount"])?;
    let err = resolve_default_base(&dir, None).expect_err("no default candidate");
    assert!(
        err.contains("`orphan` is the only branch") && !err.contains("--base HEAD~1"),
        "the lone orphan branch must say so without an unresolvable parent hint, got: {err}"
    );
    run_git_checked(&dir, &["checkout", "-q", "--orphan", "island"])?;
    run_git_checked(&dir, &["commit", "-q", "-m", "island root"])?;
    let err = resolve_default_base(&dir, None).expect_err("no default candidate");
    assert!(
        err.contains("No other branch here shares history with HEAD (`orphan`)")
            && !err.contains("--base orphan"),
        "an unrelated branch must not be offered as a base, got: {err}"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

/// A clone whose remote is not called `origin` gets no default base, and the
/// failure offers the remote's default branch as the example `--base` rather
/// than whichever branch sorts first (`upstream/base` before `upstream/main`).
#[test]
fn default_base_failure_example_prefers_the_remote_default_branch() -> std::io::Result<()> {
    let origin = unique_fixture_root("remote-default-origin")?;
    init_git_repo(&origin, "main")?;
    run_git_checked(&origin, &["branch", "base"])?;
    run_git_checked(&origin, &["branch", "a-release"])?;
    let origin_url = format!("file://{}", origin.display());
    let dir = unique_fixture_path("remote-default-clone");
    let dir_arg = dir.to_string_lossy().to_string();
    run_git_checked(
        dir.parent().unwrap_or(Path::new(".")),
        &["clone", "-q", "-o", "upstream", &origin_url, &dir_arg],
    )?;
    run_git_checked(&dir, &["checkout", "-q", "-b", "feat"])?;
    run_git_checked(&dir, &["branch", "-q", "-D", "main"])?;
    run_git_checked(
        &dir,
        &["rev-parse", "--verify", "refs/remotes/upstream/HEAD"],
    )?;

    let err = resolve_default_base(&dir, None).expect_err("no origin and no local main");
    assert!(
        err.contains("Other branches here: `upstream/main`, ")
            && err.contains("for example `--base upstream/main`")
            && err.contains("`upstream/base`"),
        "the remote's default branch leads the list and the example, got: {err}"
    );

    // Without the remote's HEAD pointer, a `main`/`master` still leads.
    run_git_checked(&dir, &["remote", "set-head", "upstream", "-d"])?;
    let err = resolve_default_base(&dir, None).expect_err("no default candidate");
    assert!(
        err.contains("for example `--base upstream/main`"),
        "a main branch is the example ahead of earlier-sorting names, got: {err}"
    );

    // A local branch that only ends in `/main` is not a default branch: Git
    // lists local refs first, so a suffix match would make it the example.
    run_git_checked(&dir, &["branch", "-q", "feature/main", "upstream/main"])?;
    let err = resolve_default_base(&dir, None).expect_err("no default candidate");
    assert!(
        err.contains("for example `--base upstream/main`") && err.contains("`feature/main`"),
        "`feature/main` is listed but never leads, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    ignore_remove_dir_all(&origin);
    Ok(())
}

/// #16955: a typo'd `--base` in a shallow single-branch clone is a spelling
/// problem first. A close ref name leads as a did-you-mean before the
/// conditional widening; a name with no close match says "no ref named" before the conditional
/// widening; the genuinely missing `origin/<branch>` keeps the widening advice.
#[test]
fn typo_base_in_single_branch_shallow_clone_leads_with_spelling() -> std::io::Result<()> {
    let origin = unique_fixture_root("typo-base-origin")?;
    init_git_repo(&origin, "main")?;
    run_git_checked(&origin, &["checkout", "-b", "feat"])?;
    fs::write(origin.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
    run_git_checked(&origin, &["add", "."])?;
    run_git_checked(&origin, &["commit", "-m", "feat"])?;
    run_git_checked(&origin, &["checkout", "main"])?;
    let origin_url = format!("file://{}", origin.display());
    let dir = unique_fixture_path("typo-base-shallow");
    let dir_arg = dir.to_string_lossy().to_string();
    run_git_checked(
        dir.parent().unwrap_or(Path::new(".")),
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--branch",
            "feat",
            &origin_url,
            &dir_arg,
        ],
    )?;
    assert!(origin_tracks_a_single_branch(&dir, None));

    let err = load_diff(&dir, Some("fea"), None, None).expect_err("`fea` is a typo");
    // A close match leads with the spelling fix, but `fea` could still be a
    // real upstream branch this single-branch clone never fetched, so the
    // root-bound widening follows as the conditional repair.
    let mean_at = err.find("did you mean `feat`");
    let widen_at = err.find("remote set-branches origin \"*\"");
    assert!(
        err.starts_with("the base `fea` does not resolve")
            && err.contains("No ref named `fea`")
            && err.contains("If `fea` is a branch on origin")
            && err.contains("git -C ")
            && err.contains("fetch --unshallow origin")
            && err.contains("rerun with `--base origin/fea`")
            && matches!((mean_at, widen_at), (Some(m), Some(w)) if m < w),
        "a close typo leads with a did-you-mean, then the conditional widening, got: {err}"
    );
    let err = load_diff(&dir, Some("origin/fea"), None, None).expect_err("typo");
    assert!(
        err.contains("did you mean `origin/feat`")
            && err.contains("If `fea` is a branch on origin"),
        "a close remote-qualified typo gets the did-you-mean and names the upstream branch, got: {err}"
    );
    // The widening fetches from origin, so a near-miss qualified by another
    // configured remote gets the did-you-mean alone.
    run_git_checked(&dir, &["remote", "add", "upstream", &origin_url])?;
    run_git_checked(&dir, &["update-ref", "refs/remotes/upstream/feat", "HEAD"])?;
    let err = load_diff(&dir, Some("upstream/fea"), None, None).expect_err("typo");
    assert!(
        err.contains("did you mean `upstream/feat`") && !err.contains("set-branches"),
        "another remote's near-miss is not told to widen origin, got: {err}"
    );
    // A ref that exists but names no commit is never its own correction.
    run_git_checked(&dir, &["tag", "treetag", "HEAD^{tree}"])?;
    let err = load_diff(&dir, Some("treetag"), None, None).expect_err("a tree is no commit");
    assert!(
        err.contains("`treetag` exists here but does not name a commit")
            && !err.contains("No ref named")
            && !err.contains("did you mean `treetag`"),
        "a present ref is not suggested as its own spelling, got: {err}"
    );
    // Nor is a commitless ref offered as the correction for a near name.
    let err = load_diff(&dir, Some("treeta"), None, None).expect_err("`treeta` matches nothing");
    assert!(
        err.contains("No ref named `treeta`") && !err.contains("did you mean"),
        "a ref that names no commit is never suggested, got: {err}"
    );
    let err = load_diff(&dir, Some("nope"), None, None).expect_err("`nope` matches nothing");
    assert!(
        err.starts_with("the base `nope` does not resolve")
            && err.contains("No ref named `nope`")
            && err.contains("check the spelling")
            && err.contains("remote set-branches origin \"*\"")
            && err.contains("git -C ")
            && !err.contains("did you mean"),
        "a name with no close match says so before the widening, got: {err}"
    );
    // The widening creates `origin/main`, never a local `main`, so the
    // advice names the remote-tracking rerun.
    let err = load_diff(&dir, Some("main"), None, None).expect_err("`main` was never fetched");
    assert!(
        err.contains("No ref named `main`") && err.contains("rerun with `--base origin/main`"),
        "a plain upstream branch name gets the remote-tracking rerun, got: {err}"
    );
    let err = load_diff(&dir, Some("origin/main"), None, None).expect_err("never fetched");
    assert!(
        err.contains(WIDEN_ORIGIN_COMMAND) && !err.contains("No ref named"),
        "a plausible upstream ref keeps the widening advice, got: {err}"
    );
    // Following the printed widening makes the named rerun base resolve.
    run_git_checked(&dir, &["remote", "set-branches", "origin", "*"])?;
    run_git_checked(&dir, &["fetch", "-q", "--unshallow", "origin"])?;
    run_git_checked(
        &dir,
        &["rev-parse", "--verify", "-q", "origin/main^{commit}"],
    )?;
    for path in [&origin, &dir] {
        ignore_remove_dir_all(path);
    }
    Ok(())
}

/// `git clone --depth 1` is single-branch: `--unshallow` alone deepens
/// the tracked branch and never creates `origin/main`. The advice must
/// name the widening step, and following it must make the default base
/// resolve. A wildcard clone at the same depth is the control.
#[test]
fn single_branch_shallow_clone_advice_widens_before_unshallow() -> std::io::Result<()> {
    let origin = unique_fixture_root("single-branch-origin")?;
    init_git_repo(&origin, "main")?;
    run_git_checked(&origin, &["checkout", "-b", "feat"])?;
    fs::write(origin.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
    run_git_checked(&origin, &["add", "."])?;
    run_git_checked(&origin, &["commit", "-m", "feat"])?;
    // The remote's default branch stays `main`, as on a hosted remote.
    run_git_checked(&origin, &["checkout", "main"])?;
    let origin_url = format!("file://{}", origin.display());
    let clone = |label: &str, extra: &[&str]| -> std::io::Result<PathBuf> {
        let dir = unique_fixture_path(label);
        let dir_arg = dir.to_string_lossy().to_string();
        let mut args = vec!["clone", "-q", "--depth", "1", "--branch", "feat"];
        args.extend_from_slice(extra);
        args.push(&origin_url);
        args.push(&dir_arg);
        run_git_checked(dir.parent().unwrap_or(Path::new(".")), &args)?;
        Ok(dir)
    };

    let single = clone("single-branch-shallow", &[])?;
    assert!(origin_tracks_a_single_branch(&single, None));
    let err = resolve_default_base(&single, None).expect_err("the base was never fetched");
    assert!(
        err.contains("tracks a single branch")
            && err.contains(WIDEN_ORIGIN_COMMAND)
            && err.contains("git fetch --unshallow origin"),
        "a single-branch shallow clone must name the widening step, got: {err}"
    );
    for base in ["origin/main", "origin/main~1"] {
        let err =
            load_diff(&single, Some(base), None, None).expect_err("origin/main was never fetched");
        assert!(
            err.contains(WIDEN_ORIGIN_COMMAND) && err.contains("git fetch --unshallow origin"),
            "an explicit base on an absent branch must name the widening step, got: {err}"
        );
    }
    // An ancestor offset needs depth only, not another branch.
    let err = load_diff(&single, Some("HEAD~1"), None, None)
        .expect_err("a depth-1 clone has no parent commit");
    assert!(
        err.contains("git fetch --unshallow") && !err.contains(WIDEN_ORIGIN_COMMAND),
        "an ancestor base needs only the unshallow repair, got: {err}"
    );

    // The old advice alone does not repair it, and the full clone it
    // leaves still names the widening step.
    run_git_checked(&single, &["fetch", "-q", "--unshallow", "origin"])?;
    let err = resolve_default_base(&single, None).expect_err("unshallow fetched no base");
    assert!(
        err.contains("tracks a single branch") && err.contains(WIDEN_ORIGIN_COMMAND),
        "a full single-branch clone must still name the widening step, got: {err}"
    );
    // So does a base the user named: `git fetch origin` alone would repeat
    // the same failure (#21185).
    for base in ["origin/main", "main"] {
        let err = load_diff(&single, Some(base), None, None).expect_err("main was never fetched");
        assert!(
            err.contains(WIDEN_ORIGIN_COMMAND)
                && err.contains("then run `git fetch origin`")
                && !err.contains("Fetch the ref"),
            "{base} in a full single-branch clone must name the widening step, got: {err}"
        );
    }
    // Following the advice does.
    run_git_checked(&single, &["remote", "set-branches", "origin", "*"])?;
    run_git_checked(&single, &["fetch", "-q", "origin"])?;
    assert_eq!(
        resolve_default_base(&single, None).as_deref(),
        Ok("origin/main")
    );

    // Control: Git only honours `--no-single-branch` for a shallow
    // clone, and that clone keeps the wildcard refspec.
    let wide = clone("wide-shallow", &["--no-single-branch"])?;
    assert!(!origin_tracks_a_single_branch(&wide, None));
    assert!(!origin_tracks_a_single_branch(&origin, None), "no origin");

    for dir in [&origin, &single, &wide] {
        ignore_remove_dir_all(dir);
    }
    Ok(())
}

#[test]
fn missing_merge_base_names_shallow_clone_or_unrelated_history() -> std::io::Result<()> {
    // `actions/checkout` clones one commit deep by default. Fetching the
    // base tip alone leaves `origin/main...HEAD` with no merge base, and
    // raw `fatal: ... no merge base` names neither the cause nor the fix.
    let origin = unique_fixture_root("no-merge-base-origin")?;
    init_git_repo(&origin, "main")?;
    run_git_checked(&origin, &["checkout", "-b", "feat"])?;
    fs::write(origin.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
    run_git_checked(&origin, &["add", "."])?;
    run_git_checked(&origin, &["commit", "-m", "feat"])?;
    run_git_checked(&origin, &["checkout", "main"])?;
    fs::write(origin.join("README"), "moved on")?;
    run_git_checked(&origin, &["commit", "-am", "main moves"])?;

    let shallow = unique_fixture_path("no-merge-base-shallow");
    let origin_url = format!("file://{}", origin.display());
    let parent = shallow.parent().unwrap_or(Path::new("."));
    let shallow_arg = shallow.to_string_lossy().to_string();
    run_git_checked(
        parent,
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--branch",
            "feat",
            &origin_url,
            &shallow_arg,
        ],
    )?;
    run_git_checked(
        &shallow,
        &[
            "fetch",
            "-q",
            "--depth",
            "1",
            "origin",
            "main:refs/remotes/origin/main",
        ],
    )?;
    let err = load_diff(&shallow, Some("HEAD~1"), None, None)
        .expect_err("a depth-1 clone has no parent commit");
    assert!(
        err.contains("does not resolve to a commit") && err.contains("git fetch --unshallow"),
        "an ancestor base in a shallow clone must name the unshallow repair, got: {err}"
    );
    let err = load_diff(&shallow, Some("origin/main"), None, None)
        .expect_err("a shallow clone has no merge base");
    assert!(
        err.starts_with("git diff failed:") && err.contains("no merge base"),
        "the git failure text stays intact, got: {err}"
    );
    assert!(
        err.contains("shallow clone") && err.contains("fetch-depth: 0"),
        "a shallow clone must be named with its repair, got: {err}"
    );

    // A full clone with truly unrelated histories gets the other cause.
    run_git_checked(&origin, &["checkout", "-q", "--orphan", "island"])?;
    run_git_checked(&origin, &["commit", "-q", "-m", "island"])?;
    let err = load_diff(&origin, Some("main"), None, None)
        .expect_err("unrelated histories have no merge base");
    assert!(
        err.contains("unrelated histories") && !err.contains("shallow clone"),
        "a full clone must not be diagnosed as shallow, got: {err}"
    );
    ignore_remove_dir_all(&shallow);
    ignore_remove_dir_all(&origin);
    Ok(())
}

#[test]
fn member_root_diff_is_scoped_and_relative_to_the_member() -> std::io::Result<()> {
    // `ripr check --root crates/core` inside a workspace: paths must be
    // relative to the member so they resolve under `--root`, and
    // changes outside the member are not in its scope.
    let dir = unique_fixture_root("member-root-relative")?;
    init_git_repo(&dir, "main")?;
    fs::create_dir_all(dir.join("crates/core/src"))?;
    fs::write(
        dir.join("crates/core/src/lib.rs"),
        "pub fn f() -> bool { 1 > 0 }\n",
    )?;
    fs::write(dir.join("other.rs"), "pub fn g() -> bool { 1 > 0 }\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "base"])?;
    fs::write(
        dir.join("crates/core/src/lib.rs"),
        "pub fn f() -> bool { 1 >= 0 }\n",
    )?;
    fs::write(dir.join("other.rs"), "pub fn g() -> bool { 1 >= 0 }\n")?;
    run_git_checked(&dir, &["commit", "-am", "change"])?;

    let member = dir.join("crates/core");
    for text in [
        load_diff(&member, Some("HEAD~1"), None, None).map_err(std::io::Error::other)?,
        load_worktree_diff(&member, Some("HEAD~1"), None).map_err(std::io::Error::other)?,
        load_diff_range(&member, "HEAD~1", "HEAD").map_err(std::io::Error::other)?,
    ] {
        assert!(
            text.contains("+++ b/src/lib.rs"),
            "member paths must be relative to the member root: {text}"
        );
        assert!(
            !text.contains("crates/core/") && !text.contains("other.rs"),
            "nothing outside the member root may enter its diff: {text}"
        );
    }
    let top = load_diff(&dir, Some("HEAD~1"), None, None).map_err(std::io::Error::other)?;
    assert!(
        top.contains("+++ b/crates/core/src/lib.rs") && top.contains("+++ b/other.rs"),
        "the repository top level keeps every path: {top}"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn unclassified_git_diff_failure_names_the_manual_probe() -> std::io::Result<()> {
    // `diff.renames` is validated only when git runs diff, so the failure
    // classifies no hint branch; the message must stay prefixed and name
    // the manual probe instead of leaving raw stderr as the only text
    // (#9604 batch E).
    let dir = unique_fixture_root("unclassified-diff-tail")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    fs::write(dir.join("src.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "base"])?;
    fs::write(dir.join("src.rs"), "pub fn f() -> bool { 1 >= 0 }\n")?;
    run_git_checked(&dir, &["commit", "-am", "change"])?;
    run_git_checked(&dir, &["config", "diff.renames", "not-a-boolean"])?;

    let err = load_diff(&dir, Some("HEAD~1"), None, None)
        .expect_err("a diff-time config failure must surface");
    assert!(
        err.starts_with("git diff failed:"),
        "the consumer-facing prefix must stay intact, got: {err}"
    );
    assert!(
        err.contains("Re-run `git -C ") && err.contains("to see Git's full error"),
        "an unclassified failure must name the manual probe, got: {err}"
    );
    assert!(
        !err.contains("not-a-boolean") || err.chars().count() < 1200,
        "the displayed stderr must stay bounded, got {len} chars",
        len = err.chars().count()
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn explicit_base_is_used_as_is_without_resolution() -> std::io::Result<()> {
    // When an explicit base is given, load_diff does not attempt resolution.
    // A nonexistent explicit base must fail naming the ref the user chose,
    // never the auto-resolve message (that would mean we silently
    // substituted it).
    let dir = unique_fixture_root("explicit-base-no-subst")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let result = load_diff(&dir, Some("nonexistent-branch-xyz"), None, None);
    let err = result.expect_err("expected error for nonexistent explicit base");
    assert!(
        !err.contains("could not resolve a default base"),
        "explicit base must not trigger auto-resolve fallback; got: {err}"
    );
    assert!(
        err.contains("nonexistent-branch-xyz") || err.contains("git diff failed"),
        "expected error naming the chosen ref, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn unresolvable_explicit_base_reports_the_ref_instead_of_git_usage_advice() -> std::io::Result<()> {
    // The user-facing defect: `ripr check --base origin/main` in a repo with
    // no `origin` used to print git's raw `ambiguous argument` text, whose
    // remedy ("use `--` to separate paths from revisions") addresses a
    // mistake the user did not make. The failure now names the ref, says the
    // analysis did not run, and gives the two real next actions.
    let dir = unique_fixture_root("explicit-base-named-failure")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let err = load_diff(&dir, Some("origin/main"), None, None)
        .expect_err("expected error for a base with no origin remote");

    assert!(
        err.contains("`origin/main`"),
        "expected the chosen ref to be named, got: {err}"
    );
    assert!(
        err.contains("does not resolve to a commit"),
        "expected the named non-resolution state, got: {err}"
    );
    assert!(
        err.contains("the analysis did not run"),
        "expected an explicit did-not-run boundary so an unresolvable base \
             is never read as an empty result, got: {err}"
    );
    // #9277: the repair sentence and the alternative join with a comma, not
    // a bare "or" that fuses onto the previous clause.
    assert!(
        err.contains(
            ", or choose another ref this repository has (`git branch --all` lists its branches)."
        ),
        "expected the repair and the alternative to be separate clauses, got: {err}"
    );
    // The user's own input was the bad `--base`, so the closing advice
    // must not tell them to pass `--base <ref>` again.
    assert!(
        !err.contains("pass `--base <ref>`"),
        "the failing --base must not be answered with the same flag, got: {err}"
    );
    // Discriminator: git's usage advice for a different mistake must be gone.
    assert!(
        !err.contains("ambiguous argument") && !err.contains("separate paths from revisions"),
        "raw git usage advice must not reach the user, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn ancestor_anchor_extracts_the_revision_a_suffix_is_relative_to() {
    for (relative, anchor) in [
        ("HEAD~1", "HEAD"),
        ("main^", "main"),
        ("main~2", "main"),
        ("origin/main~3", "origin/main"),
        ("feature/x^2", "feature/x"),
    ] {
        assert_eq!(ancestor_anchor(relative), Some(anchor), "{relative}");
    }
    // Plain refs, hashes, reflog/upstream forms and anchorless suffixes
    // keep the existing advice.
    for other in [
        "main",
        "origin/main",
        "abc1234",
        "HEAD@{1}",
        "@{u}",
        "~2",
        "^HEAD",
    ] {
        assert_eq!(ancestor_anchor(other), None, "{other}");
    }
}

#[test]
fn remote_name_is_plain_allows_plain_names_and_denies_hostile_ones() {
    for plain in ["origin", "fork", "upstream-1", "my.remote_name"] {
        assert!(remote_name_is_plain(plain), "{plain}");
    }
    // Negative cases: anything that could become a flag, a second
    // command, or a substitution falls back to plain `git fetch`.
    for hostile in [
        "",
        "-x",
        "--upload-pack=x",
        "a b",
        "a;b",
        "a|b",
        "a&b",
        "$(x)",
        "`x`",
        "a/b",
        "a\\b",
        "..",
        "é",
    ] {
        assert!(!remote_name_is_plain(hostile), "{hostile}");
    }
}

#[test]
fn revision_range_repair_names_the_end_the_flag_wants() {
    // #14238: `--base` wants the range's start, `--head` its end, for
    // both range spellings.
    for (range, start, end) in [
        ("main..HEAD", "main", "HEAD"),
        (
            "origin/main...feature/topic",
            "origin/main",
            "feature/topic",
        ),
        ("v1.2.0..HEAD~1", "v1.2.0", "HEAD~1"),
    ] {
        let base = revision_range_repair(range, "--base");
        assert_eq!(
            base.as_deref(),
            Some(
                format!(
                    "`{range}` is a revision range, and `--base` takes one revision: ripr \
                         builds the range itself, from that revision's merge base to the head it \
                         analyzes. Pass the range's start: `--base {start}`"
                )
                .as_str()
            ),
            "{range}"
        );
        let head = revision_range_repair(range, "--head");
        assert_eq!(
            head.as_deref(),
            Some(
                format!(
                    "`{range}` is a revision range, and `--head` takes one revision: ripr \
                         builds the range itself, from `--base` to that revision. Pass the \
                         range's end: `--head {end}`"
                )
                .as_str()
            ),
            "{range}"
        );
    }
}

#[test]
fn revision_range_repair_quotes_no_missing_or_unsafe_end() {
    // An open range has no end to quote for the flag that wants it, and
    // an end that could read as a flag or a second command is never
    // interpolated into a suggested command line.
    for (range, flag) in [
        ("main..", "--head"),
        ("..main", "--base"),
        ("..", "--base"),
        ("-x..HEAD", "--base"),
        ("main; rm -rf ~..HEAD", "--base"),
        ("`id`..HEAD", "--base"),
        ("main..$(id)", "--head"),
        ("a..b..c", "--head"),
    ] {
        let repair = revision_range_repair(range, flag).unwrap_or_default();
        let wanted = if flag == "--head" { "end" } else { "start" };
        assert!(
            repair.ends_with(&format!("Pass the range's {wanted} revision alone")),
            "{range} {flag}: {repair}"
        );
        assert!(
            !repair.contains(&format!("`{flag} ")),
            "{range} {flag}: no command may be suggested: {repair}"
        );
    }
    // The other end of an open range is still named.
    assert!(
        revision_range_repair("main..", "--base")
            .is_some_and(|repair| repair.ends_with("Pass the range's start: `--base main`"))
    );
    assert!(
        revision_range_repair("..topic", "--head")
            .is_some_and(|repair| repair.ends_with("Pass the range's end: `--head topic`"))
    );
}

#[test]
fn revision_range_repair_leaves_single_revisions_alone() {
    for single in [
        "main",
        "origin/main",
        "v1.2.0",
        "release-1.x",
        "HEAD~3",
        "topic@{1}",
        "refs/heads/main",
        "a.b",
        "",
        // Free text that may hold dots is not a range.
        ":/fix the parser..",
        "main^{/wip..done}",
        "main^{/wip...done}",
        "main^{/unterminated..search",
        ":../src/lib.rs",
        "caf\u{e9}.bar",
    ] {
        assert_eq!(revision_range_repair(single, "--base"), None, "{single}");
        assert_eq!(revision_range_repair(single, "--head"), None, "{single}");
    }
}

#[test]
fn revision_range_separator_is_read_outside_a_commit_message_search() {
    // A search can be one end of a real range: the separator after its
    // closing brace still splits, and dots inside the braces never do.
    for (range, start, end) in [
        ("HEAD^{/fix}..HEAD", "HEAD^{/fix}", "HEAD"),
        ("HEAD^{/fix..more}...topic", "HEAD^{/fix..more}", "topic"),
        ("main..HEAD^{/wip..done}", "main", "HEAD^{/wip..done}"),
        ("v1^{/a}^{/b..c}..v2", "v1^{/a}^{/b..c}", "v2"),
        ("caf\u{e9}..HEAD", "caf\u{e9}", "HEAD"),
    ] {
        assert_eq!(split_revision_range(range), Some((start, end)), "{range}");
    }
    // The search end is named in words, never quoted as a command; the
    // plain end still is.
    let base = revision_range_repair("HEAD^{/fix}..HEAD", "--base").unwrap_or_default();
    assert!(
        base.starts_with("`HEAD^{/fix}..HEAD` is a revision range, and `--base` takes one")
            && base.ends_with("Pass the range's start revision alone"),
        "{base}"
    );
    let head = revision_range_repair("HEAD^{/fix}..HEAD", "--head").unwrap_or_default();
    assert!(
        head.ends_with("Pass the range's end: `--head HEAD`"),
        "{head}"
    );
}

#[test]
fn missing_ref_repair_answers_a_range_before_any_remote_or_spelling_advice() -> std::io::Result<()>
{
    // #14238: with one remote configured, a plain missing branch is told
    // to fetch it (the control); a range is not, in either flag.
    let dir = unique_fixture_root("missing-ref-revision-range")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(
        &dir,
        &["remote", "add", "origin", "https://example.test/fork.git"],
    )?;

    let control = missing_ref_repair(&dir, "no-such-branch", "--base", None);
    assert!(
        control.contains("git fetch origin") && control.contains("origin/no-such-branch"),
        "fixture precondition: a plain missing branch gets the fetch advice, got: {control}"
    );
    for flag in ["--base", "--head"] {
        for range in [
            "main..HEAD",
            "main...HEAD",
            "main..",
            "..main",
            "HEAD^{/fix}..HEAD",
        ] {
            let repair = missing_ref_repair(&dir, range, flag, None);
            assert!(
                repair.contains(&format!("`{range}` is a revision range"))
                    && repair.contains(&format!("`{flag}` takes one revision")),
                "{flag} {range}: {repair}"
            );
            for wrong in [
                "git fetch",
                "Check the spelling",
                "fetched branch",
                "origin/",
            ] {
                assert!(
                    !repair.contains(wrong),
                    "{flag} {range}: a range must get no `{wrong}` advice, got: {repair}"
                );
            }
        }
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_names_the_add_remote_step_when_no_remote_exists() -> std::io::Result<()> {
    let dir = unique_fixture_root("missing-ref-no-remote")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let repair = missing_ref_repair(&dir, "no-such-ref-5252", "--base", None);
    assert!(
        repair.contains("No git remote is configured")
            && repair.contains("`no-such-ref-5252`")
            && repair.contains("git remote add")
            && repair.contains("Check the spelling of `no-such-ref-5252`"),
        "a remote-less repo must get the spelling check and add-remote step naming the ref, got: {repair}"
    );
    assert!(
        !repair.contains("git fetch origin"),
        "the repair must not prescribe a remote the repo lacks, got: {repair}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

/// A first run often passes the wrong default branch name (`--base main`
/// in a `master` repository) or mistypes a local branch. The repair leads
/// with the local branch it meant; a name with no close local branch keeps
/// the spelling and remote advice.
#[test]
fn missing_ref_repair_suggests_the_local_branch_it_meant() -> std::io::Result<()> {
    let dir = unique_fixture_root("missing-ref-local-near-miss")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "master")?;
    run_git_checked(&dir, &["branch", "feature"])?;

    let repair = missing_ref_repair(&dir, "main", "--base", None);
    assert_eq!(
        repair, "No ref named `main` exists here; did you mean `master` (`--base master`)",
        "the default-branch swap leads, and a remote-less repo gets no add-remote step"
    );
    let repair = missing_ref_repair(&dir, "featrue", "--base", None);
    assert!(
        repair.starts_with("No ref named `featrue` exists here; did you mean `feature`"),
        "a close local branch is the did-you-mean, got: {repair}"
    );
    let repair = missing_ref_repair(&dir, "nope", "--base", None);
    assert!(
        repair.contains("Check the spelling of `nope`") && !repair.contains("did you mean"),
        "no close local branch keeps the spelling advice, got: {repair}"
    );

    // With a remote, the branch may still live there: the fetch stays as
    // the conditional alternative after the did-you-mean.
    run_git_checked(
        &dir,
        &["remote", "add", "origin", "https://example.invalid/r.git"],
    )?;
    let repair = missing_ref_repair(&dir, "main", "--base", None);
    let mean_at = repair.find("did you mean `master` (`--base master`)");
    let fetch_at = repair.find(
        "If `main` is a branch on a remote instead: Fetch the ref (for example `git fetch origin`)",
    );
    assert!(
        matches!((mean_at, fetch_at), (Some(m), Some(f)) if m < f),
        "the did-you-mean leads and the fetch follows as the alternative, got: {repair}"
    );

    // `main` in a repository that has neither `master` nor a near name.
    let bare = unique_fixture_root("missing-ref-no-counterpart")?;
    ignore_remove_dir_all(&bare);
    init_git_repo(&bare, "trunk")?;
    let repair = missing_ref_repair(&bare, "main", "--base", None);
    assert!(
        !repair.contains("did you mean"),
        "no counterpart branch means no suggestion, got: {repair}"
    );

    ignore_remove_dir_all(&dir);
    ignore_remove_dir_all(&bare);
    Ok(())
}

#[test]
fn missing_ref_repair_names_the_remote_tracking_form_it_can_resolve() -> std::io::Result<()> {
    // #8652: a fetch creates `origin/topic`, never a local `topic`.
    // When that remote-tracking ref already resolves, the repair must
    // name the followable `--base origin/topic` (#15484: the short
    // spelling, since it resolves to exactly that ref), not
    // re-prescribe the fetch that already happened.
    let dir = unique_fixture_root("missing-ref-remote-tracking")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(
        &dir,
        &["remote", "add", "origin", "https://example.test/fork.git"],
    )?;
    run_git_checked(&dir, &["update-ref", "refs/remotes/origin/topic", "HEAD"])?;

    let repair = missing_ref_repair(&dir, "topic", "--base", None);
    assert!(
        repair.starts_with("The fetched branch is `origin/topic`")
            && repair.contains("--base origin/topic`"),
        "the repair must name the resolvable remote-tracking ref, got: {repair}"
    );
    let head_repair = missing_ref_repair(&dir, "topic", "--head", None);
    assert!(
        head_repair.contains("--head origin/topic`") && !head_repair.contains("--base"),
        "the head repair must name its own flag, got: {head_repair}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_tracking_advice_is_not_shadowed_by_a_tag() -> std::io::Result<()> {
    // A tag named `origin/topic` wins Git's short-name resolution over
    // `refs/remotes/origin/topic`; the advice must name the full
    // remote-tracking ref so following it loads the fetched branch.
    let dir = unique_fixture_root("missing-ref-tracking-tag-shadow")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(
        &dir,
        &["remote", "add", "origin", "https://example.test/fork.git"],
    )?;
    run_git_checked(&dir, &["commit", "--allow-empty", "-m", "second"])?;
    run_git_checked(&dir, &["update-ref", "refs/remotes/origin/topic", "HEAD"])?;
    run_git_checked(&dir, &["tag", "origin/topic", "HEAD~1"])?;

    let repair = missing_ref_repair(&dir, "topic", "--base", None);
    assert!(
        repair.contains("--base refs/remotes/origin/topic"),
        "the repair must name the unambiguous remote-tracking ref, got: {repair}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_probes_every_configured_remote() -> std::io::Result<()> {
    let dir = unique_fixture_root("missing-ref-tracking-multi-remote")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    for remote in ["origin", "upstream"] {
        run_git_checked(
            &dir,
            &["remote", "add", remote, "https://example.test/fork.git"],
        )?;
    }
    run_git_checked(&dir, &["update-ref", "refs/remotes/upstream/topic", "HEAD"])?;

    let repair = missing_ref_repair(&dir, "topic", "--base", None);
    assert!(
        repair.contains("--base upstream/topic`"),
        "the repair must name the one existing tracking ref, got: {repair}"
    );

    run_git_checked(&dir, &["update-ref", "refs/remotes/origin/topic", "HEAD"])?;
    let repair = missing_ref_repair(&dir, "topic", "--base", None);
    assert!(
        repair.contains("`origin/topic`")
            && repair.contains("`upstream/topic`")
            && !repair.contains("pass `--base origin/topic`"),
        "several tracking refs must all be named, none picked, got: {repair}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_probes_nested_branch_names() -> std::io::Result<()> {
    let dir = unique_fixture_root("missing-ref-tracking-nested")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(
        &dir,
        &["remote", "add", "origin", "https://example.test/fork.git"],
    )?;
    run_git_checked(
        &dir,
        &["update-ref", "refs/remotes/origin/feature/topic", "HEAD"],
    )?;

    let repair = missing_ref_repair(&dir, "feature/topic", "--base", None);
    assert!(
        repair.contains("--base origin/feature/topic`"),
        "a slashed branch must probe remote-tracking forms, got: {repair}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_no_remote_arm_names_remote_tracking_refs() -> std::io::Result<()> {
    // #8652: after add-remote + fetch, the branch lands as
    // `<name>/topic`; the no-remote advice must say so, or following
    // it literally re-fails on the unqualified name.
    let dir = unique_fixture_root("missing-ref-no-remote-tracking")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let repair = missing_ref_repair(&dir, "topic", "--base", None);
    assert!(
        repair.contains("<name>/topic"),
        "the no-remote repair must name the remote-tracking form, got: {repair}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_names_the_single_configured_remote() -> std::io::Result<()> {
    let dir = unique_fixture_root("missing-ref-one-remote")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    // `remote add` touches config only: no network.
    run_git_checked(
        &dir,
        &["remote", "add", "fork", "https://example.test/fork.git"],
    )?;

    let repair = missing_ref_repair(&dir, "fork/main", "--base", None);
    assert_eq!(
        repair, "Fetch the ref (for example `git fetch fork`)",
        "one configured remote is read, not assumed"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_falls_back_to_plain_fetch_for_several_remotes_or_probe_failure()
-> std::io::Result<()> {
    let dir = unique_fixture_root("missing-ref-two-remotes")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(
        &dir,
        &["remote", "add", "fork", "https://example.test/fork.git"],
    )?;
    run_git_checked(
        &dir,
        &["remote", "add", "mirror", "https://example.test/mirror.git"],
    )?;

    // Unqualified: no qualifier names a remote, so several remotes fall
    // back to the default-remote fetch (a `fork/main` ref would take the
    // qualified arm instead).
    let repair = missing_ref_repair(&dir, "no-such-ref-5252", "--base", None);
    assert_eq!(repair, "Fetch the ref (for example `git fetch`)");

    // A probe that cannot answer never invents a remote list either. A
    // bare directory is the wrong fixture here: `.cargo/config.toml`
    // points `TEMP` at the workspace `target/`, so git discovery walks up
    // to the enclosing checkout and honestly reports *its* remote. A file
    // path cannot be a work tree on any host, so the probe fails closed.
    let file_root = unique_fixture_path("missing-ref-file-root");
    ignore_remove_dir_all(&file_root);
    fs::write(&file_root, "not a directory")?;
    let repair = missing_ref_repair(&file_root, "main", "--base", None);
    assert_eq!(repair, "Fetch the ref (for example `git fetch`)");

    ignore_remove_dir_all(&dir);
    let _ = fs::remove_file(&file_root);
    Ok(())
}

#[test]
fn missing_ref_repair_names_a_configured_remote_qualifier_despite_several_remotes()
-> std::io::Result<()> {
    // #5252 item 8 (Devin): a branch tracking `fork` with a missing
    // `origin/main` needs `git fetch origin`, not a bare fetch that
    // follows the branch upstream to `fork`.
    let dir = unique_fixture_root("missing-ref-qualified")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(
        &dir,
        &["remote", "add", "fork", "https://example.test/fork.git"],
    )?;
    run_git_checked(
        &dir,
        &["remote", "add", "origin", "https://example.test/origin.git"],
    )?;

    let repair = missing_ref_repair(&dir, "origin/main", "--base", None);
    assert_eq!(repair, "Fetch the ref (for example `git fetch origin`)");

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_names_the_add_remote_step_for_an_unconfigured_qualifier()
-> std::io::Result<()> {
    // The qualifier must be configured, not merely well-formed: naming
    // `git fetch origin` when no `origin` remote exists prescribes a
    // remote the repo lacks.
    let dir = unique_fixture_root("missing-ref-unconfigured-qualifier")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(
        &dir,
        &["remote", "add", "fork", "https://example.test/fork.git"],
    )?;

    let repair = missing_ref_repair(&dir, "origin/main", "--base", None);
    assert!(
        repair.contains("No `origin` remote is configured")
            && repair.contains("`origin/main`")
            && repair.contains("git remote add origin <url>")
            && repair.contains("check the local branch name"),
        "an unconfigured qualifier must name the conditional add-remote step, got: {repair}"
    );
    assert!(
        !repair.contains("git fetch origin"),
        "the repair must not fetch an unconfigured remote, got: {repair}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_ignores_explicit_ref_paths_for_qualifier_detection() -> std::io::Result<()> {
    // Explicit `refs/*` paths are never remote-qualified: `refs/heads/x`
    // has no `refs` remote, and `refs/remotes/origin/main` must not be
    // misread as qualified by `refs`. Both fall through to the
    // count-based arms.
    let dir = unique_fixture_root("missing-ref-explicit-ref-path")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(
        &dir,
        &["remote", "add", "origin", "https://example.test/origin.git"],
    )?;

    for explicit in ["refs/heads/x", "refs/remotes/origin/main"] {
        let repair = missing_ref_repair(&dir, explicit, "--base", None);
        assert_eq!(
            repair, "Fetch the ref (for example `git fetch origin`)",
            "an explicit ref path must fall through to the singleton arm, got: {repair}"
        );
        assert!(
            !repair.contains("`refs`"),
            "no `refs` remote may be named, got: {repair}"
        );
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn missing_ref_repair_keeps_a_qualified_ref_generic_when_remotes_are_unknown() -> std::io::Result<()>
{
    // Probe failure (`None`) must never collapse into "no remote": with
    // an unanswerable probe even a well-formed `origin/main` falls back
    // to plain `git fetch` instead of reporting an unobserved absence.
    let file_root = unique_fixture_path("missing-ref-qualified-unknown");
    ignore_remove_dir_all(&file_root);
    fs::write(&file_root, "not a directory")?;
    let repair = missing_ref_repair(&file_root, "origin/main", "--base", None);
    assert_eq!(repair, "Fetch the ref (for example `git fetch`)");
    let _ = fs::remove_file(&file_root);
    Ok(())
}

#[test]
fn missing_ref_repair_never_interpolates_a_hostile_qualifier() -> std::io::Result<()> {
    // A qualifier that is not plain falls through to the count-based arms
    // instead of reaching a suggested command.
    let dir = unique_fixture_root("missing-ref-hostile-qualifier")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let repair = missing_ref_repair(&dir, "--upload-pack=x/main", "--base", None);
    assert!(
        repair.contains("No git remote is configured"),
        "a hostile qualifier must fall through to the generic arm, got: {repair}"
    );
    assert!(
        !repair.contains("git fetch --") && !repair.contains("git remote add --"),
        "a hostile qualifier must never reach a suggested command, got: {repair}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn resolvable_explicit_base_still_loads_its_diff() -> std::io::Result<()> {
    // Negative control for the preflight above: a base that does resolve is
    // analyzed exactly as before, so the new check cannot pass by rejecting
    // every explicit base.
    let dir = unique_fixture_root("explicit-base-resolvable")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    fs::write(dir.join("src.rs"), "pub fn added() -> i32 { 1 }\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "add src"])?;

    let loaded = load_diff(&dir, Some("HEAD~1"), None, None);
    assert!(
        loaded.as_ref().is_ok_and(|diff| diff.contains("src.rs")),
        "expected a resolvable explicit base to analyze the changed file, got: {loaded:?}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_load_starts_at_the_merge_base_when_the_base_moved_on() -> std::io::Result<()> {
    // The branch forks at A and changes feature.rs; the base then gains
    // B, which changes upstream.rs. The committed `main...HEAD` diff
    // names only feature.rs, and the worktree diff must cover the same
    // PR changes plus the uncommitted edit, not B reversed.
    let dir = unique_fixture_root("worktree-merge-base")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    fs::write(dir.join("feature.rs"), "fn feature() -> u32 { 1 }\n")?;
    fs::write(dir.join("upstream.rs"), "fn upstream() -> u32 { 1 }\n")?;
    fs::write(dir.join("edit.rs"), "fn edit() -> u32 { 1 }\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "A"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
    fs::write(dir.join("feature.rs"), "fn feature() -> u32 { 2 }\n")?;
    run_git_checked(&dir, &["commit", "--quiet", "-am", "feature"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
    fs::write(dir.join("upstream.rs"), "fn upstream() -> u32 { 2 }\n")?;
    run_git_checked(&dir, &["commit", "--quiet", "-am", "B"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;
    fs::write(dir.join("edit.rs"), "fn edit() -> u32 { 2 }\n")?;

    let tip_diff = run_git_checked(&dir, &["diff", "main"])?;
    assert!(
        tip_diff.contains("upstream.rs"),
        "fixture precondition: a base-tip diff must carry the base's own change:\n{tip_diff}"
    );
    let committed = load_diff(&dir, Some("main"), None, None).map_err(std::io::Error::other)?;
    assert!(
        committed.contains("feature.rs") && !committed.contains("upstream.rs"),
        "fixture precondition: the committed range names only the branch change:\n{committed}"
    );

    let loaded = load_worktree_diff_with_effective_base(&dir, Some("main"), None)
        .map_err(std::io::Error::other)?;
    assert!(
        loaded.text.contains("feature.rs") && loaded.text.contains("edit.rs"),
        "the worktree diff must keep the branch change and the uncommitted edit:\n{}",
        loaded.text
    );
    assert!(
        !loaded.text.contains("upstream.rs"),
        "the worktree diff must not report the base's later commit as a branch change:\n{}",
        loaded.text
    );
    assert_eq!(loaded.effective_base.as_deref(), Some("main"));

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_load_reports_an_unresolvable_explicit_base_by_name() -> std::io::Result<()> {
    // `--worktree` shares the same base authority, so it shares the fix.
    let dir = unique_fixture_root("worktree-base-named-failure")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let err = load_worktree_diff(&dir, Some("origin/main"), None)
        .expect_err("expected error for a worktree base with no origin remote");
    assert!(
        err.contains("`origin/main`") && err.contains("does not resolve to a commit"),
        "expected the named non-resolution state, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_load_without_merge_base_fails_closed_with_the_committed_diagnosis()
-> std::io::Result<()> {
    // #7076: the working-tree loader shared the committed path's states
    // but not its guard. With no merge base it diffed from the base tip,
    // and `git diff <base-tip>` exits 0, reporting the base tip's content
    // reversed as local changes. Both states must now fail closed with
    // the committed path's cause and repair.
    let origin = unique_fixture_root("worktree-no-merge-base-origin")?;
    init_git_repo(&origin, "main")?;
    run_git_checked(&origin, &["checkout", "-b", "feat"])?;
    fs::write(origin.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
    run_git_checked(&origin, &["add", "."])?;
    run_git_checked(&origin, &["commit", "-m", "feat"])?;
    run_git_checked(&origin, &["checkout", "main"])?;
    fs::write(origin.join("README"), "moved on")?;
    run_git_checked(&origin, &["commit", "-am", "main moves"])?;

    let shallow = unique_fixture_path("worktree-no-merge-base-shallow");
    let origin_url = format!("file://{}", origin.display());
    let parent = shallow.parent().unwrap_or(Path::new("."));
    let shallow_arg = shallow.to_string_lossy().to_string();
    run_git_checked(
        parent,
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--branch",
            "feat",
            &origin_url,
            &shallow_arg,
        ],
    )?;
    run_git_checked(
        &shallow,
        &[
            "fetch",
            "-q",
            "--depth",
            "1",
            "origin",
            "main:refs/remotes/origin/main",
        ],
    )?;
    let tip_diff = run_git_checked(&shallow, &["diff", "origin/main"])?;
    assert!(
        tip_diff.contains("lib.rs"),
        "fixture precondition: the base-tip form exits 0 with base content reversed:\n{tip_diff}"
    );
    let err = load_worktree_diff(&shallow, Some("origin/main"), None)
        .expect_err("a shallow clone has no worktree diff origin");
    assert!(
        err.contains("the working-tree diff from `origin/main` has no merge base")
            && err.contains("shallow clone")
            && err.contains("git fetch --unshallow")
            && err.contains("fetch-depth: 0"),
        "a shallow clone must name the worktree subject with its repair, got: {err}"
    );

    // A full clone with truly unrelated histories gets the other cause.
    run_git_checked(&origin, &["checkout", "-q", "--orphan", "island"])?;
    run_git_checked(&origin, &["commit", "-q", "-m", "island"])?;
    let err = load_worktree_diff(&origin, Some("main"), None)
        .expect_err("unrelated histories have no worktree diff origin");
    assert!(
        err.contains("unrelated histories") && !err.contains("shallow clone"),
        "a full clone must not be diagnosed as shallow, got: {err}"
    );
    ignore_remove_dir_all(&shallow);
    ignore_remove_dir_all(&origin);
    Ok(())
}

#[test]
fn explicit_base_on_unborn_head_names_no_commits_not_spelling() -> std::io::Result<()> {
    // The default-base failure tells the user to commit once and then pass
    // `--base HEAD`; before any commit that same explicit base must say
    // "no commits yet", not blame the spelling of `HEAD` or ask for a remote.
    let dir = unique_fixture_root("explicit-base-unborn-head")?;
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    run_git_checked(&dir, &["init", "-q"])?;
    fs::write(dir.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
    run_git_checked(&dir, &["add", "."])?;
    let err = resolve_effective_base(&dir, Some("HEAD"), None)
        .expect_err("an unborn HEAD resolves no base");
    assert!(
        err.contains("`HEAD`") && err.contains("no commits yet"),
        "an unborn HEAD must be named as the cause, got: {err}"
    );
    assert!(
        !err.contains("spelling") && !err.contains("git remote add"),
        "no spelling or remote advice for an unborn HEAD, got: {err}"
    );
    // #16959: the refusal names the `--worktree` route, the same one the
    // default-base failure prints, bound to the selected root.
    let route = unborn_route(&dir);
    assert!(
        err.contains("--base HEAD --worktree`") && err.contains(&route),
        "an unborn `--base HEAD` must name the shared route {route}, got: {err}"
    );
    let default_err = resolve_effective_base(&dir, None, None)
        .expect_err("an unborn HEAD resolves no default base");
    assert!(
        default_err.contains(&route),
        "check's default-base failure must print the same route {route}, got: {default_err}"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_load_with_unborn_head_names_head_not_a_merge_base() -> std::io::Result<()> {
    // #7076: an unborn HEAD has no merge base with anything, but the cause
    // is the missing HEAD, not unrelated histories — no `--base` repair
    // can help until the tree is committed or an existing branch is
    // checked out.
    let dir = unique_fixture_root("worktree-unborn-head")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    fs::write(dir.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "base"])?;
    run_git_checked(&dir, &["checkout", "-q", "--orphan", "empty"])?;
    fs::write(dir.join("lib.rs"), "pub fn f() -> bool { 1 >= 0 }\n")?;

    let tip_diff = run_git_checked(&dir, &["diff", "main"])?;
    assert!(
        tip_diff.contains("lib.rs"),
        "fixture precondition: the base-tip form exits 0 on an unborn HEAD:\n{tip_diff}"
    );
    let err = load_worktree_diff(&dir, Some("main"), None)
        .expect_err("an unborn HEAD has no worktree diff origin");
    assert!(
        err.contains("HEAD does not resolve to a commit") && err.contains("unborn"),
        "an unborn HEAD must be named as the cause, got: {err}"
    );
    assert!(
        !err.contains("unrelated histories") && !err.contains("has no merge base"),
        "an unborn HEAD must not be diagnosed as unrelated histories, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_load_with_damaged_store_names_damage_not_unrelated_history() -> std::io::Result<()> {
    // #7076 review: `merge-base` walks history, so a missing shared
    // object fails it while both tips still resolve. That is damage, not
    // unrelated histories: the `--base` repair cannot restore an object.
    let dir = unique_fixture_root("worktree-damaged-store")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    // The missing object below must stay a loose file, never packed.
    run_git_checked(&dir, &["config", "gc.auto", "0"])?;
    fs::write(dir.join("a.txt"), "a\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "A"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
    fs::write(dir.join("b.txt"), "b\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "F"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
    fs::write(dir.join("c.txt"), "c\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "B"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;

    let fork = run_git_checked(&dir, &["rev-parse", "main~1"])?;
    let fork = fork.trim();
    let object = dir.join(".git/objects").join(&fork[..2]).join(&fork[2..]);
    assert!(
        object.is_file(),
        "fixture precondition: the fork-point object must be loose at {}",
        object.display()
    );
    fs::remove_file(&object)?;
    let tip_diff = run_git_checked(&dir, &["diff", "main"])?;
    assert!(
        tip_diff.contains("b.txt"),
        "fixture precondition: the base-tip form exits 0 on a damaged store:\n{tip_diff}"
    );
    let err = load_worktree_diff(&dir, Some("main"), None)
        .expect_err("a damaged store has no worktree diff origin");
    assert!(
        err.contains("damaged object store") && err.contains("git fsck"),
        "damage must keep the object-restoration repair, got: {err}"
    );
    assert!(
        !err.contains("unrelated histories"),
        "damage must not be diagnosed as unrelated histories, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_load_with_deleted_head_tip_names_damage_not_ref_repair() -> std::io::Result<()> {
    // #7076 review: an unpeeled `rev-parse HEAD` returns the stored ID
    // without reading the object, so a deleted tip commit still
    // "resolves" while `merge-base` refuses with `Not a valid commit
    // name`. That is object damage (restore the object), not an unborn
    // branch and not a config/ref-file repair.
    let dir = unique_fixture_root("worktree-deleted-head-tip")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    // The missing object below must stay a loose file, never packed.
    run_git_checked(&dir, &["config", "gc.auto", "0"])?;
    fs::write(dir.join("a.txt"), "a\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "A"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
    fs::write(dir.join("b.txt"), "b\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "F"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
    fs::write(dir.join("c.txt"), "c\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "B"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;

    let tip = run_git_checked(&dir, &["rev-parse", "feature"])?;
    let tip = tip.trim();
    let object = dir.join(".git/objects").join(&tip[..2]).join(&tip[2..]);
    assert!(
        object.is_file(),
        "fixture precondition: the tip object must be loose at {}",
        object.display()
    );
    fs::remove_file(&object)?;
    let stale = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
    assert_eq!(
        stale.trim(),
        tip,
        "fixture precondition: the unpeeled ref still resolves to the stale ID"
    );
    run_git_checked(&dir, &["merge-base", "main", "feature"])
        .expect_err("a deleted tip must refuse merge-base");
    let err = load_worktree_diff(&dir, Some("main"), None)
        .expect_err("a deleted tip has no worktree diff origin");
    assert!(
        err.contains("damaged object store") && err.contains("git fsck"),
        "a deleted tip must keep the object-restoration repair, got: {err}"
    );
    assert!(
        !err.contains("correct or restore")
            && !err.contains("unrelated histories")
            && !err.contains("does not resolve to a commit"),
        "a deleted tip is damage, not a ref repair or an unborn branch, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn worktree_load_with_cyclic_replace_preserves_git_refusal() -> std::io::Result<()> {
    // #7076 review: only Git's genuine no-merge-base result (exit 1
    // without a message) takes the unrelated-histories diagnosis. A
    // refusal such as cyclic `refs/replace` (exit 128) must preserve
    // Git's own reason with the named-file repair: no `--base` repair
    // can fix a replace cycle.
    let dir = unique_fixture_root("worktree-cyclic-replace")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    fs::write(dir.join("a.txt"), "a\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "A"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
    fs::write(dir.join("b.txt"), "b\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "F"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
    fs::write(dir.join("c.txt"), "c\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "B"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;

    let fork = run_git_checked(&dir, &["rev-parse", "main~1"])?;
    let tip = run_git_checked(&dir, &["rev-parse", "feature"])?;
    run_git_checked(&dir, &["replace", fork.trim(), tip.trim()])?;
    run_git_checked(&dir, &["replace", tip.trim(), fork.trim()])?;
    run_git_checked(&dir, &["merge-base", "main", "feature"])
        .expect_err("cyclic replace refs must refuse merge-base");
    let err = load_worktree_diff(&dir, Some("main"), None)
        .expect_err("a refused merge-base has no worktree diff origin");
    assert!(
        err.contains("replace depth") && err.contains("correct or restore"),
        "a refusal must preserve Git's reason with the named-file repair, got: {err}"
    );
    assert!(
        !err.contains("unrelated histories"),
        "a refusal must not be diagnosed as unrelated histories, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn git_reason_line_is_terminal_safe_bounded_and_anchored() {
    let hostile = format!(
        "warning: x\nfatal: bad line \u{1b}[2J\u{202e}{}\n",
        "z".repeat(900)
    );
    let line = git_reason_line(hostile.as_bytes()).unwrap_or_default();
    assert!(line.starts_with("fatal: bad line "), "{line}");
    assert!(
        !line.contains('\u{1b}') && !line.contains('\u{202e}'),
        "{line}"
    );
    assert!(line.contains("\\u{1b}"), "{line}");
    assert!(line.chars().count() <= GIT_REASON_MAX_CHARS + 1, "{line}");
    assert!(line.ends_with('…'), "{line}");
    assert_eq!(git_reason_line(b"hint: nothing fatal here\n"), None);
}

#[test]
fn environment_config_rejection_is_anchored_to_git_diagnostics() {
    assert!(git_stderr_rejects_environment_config(
        "error: bogus count in GIT_CONFIG_COUNT\nfatal: unable to parse command-line config\n"
    ));
    assert!(git_stderr_rejects_environment_config(
        "error: missing config key GIT_CONFIG_KEY_0\n"
    ));
    assert!(!git_stderr_rejects_environment_config(
        "fatal: bad config line 1 in file /tmp/GIT_CONFIG_dir/.git/config\n"
    ));
}

#[test]
fn no_repository_reasons_cover_both_git_spellings_of_a_non_repository_gitdir() {
    // Older Git (2.43) and newer Git (hosted Windows runners, #9661) name a
    // gitfile whose existing target is not a repository differently; both
    // are "no repository here", not repository damage.
    // `check-local-context` forbids drive-letter path literals.
    let drive = "F:";
    for reason in [
        "fatal: not a git repository: /work/admin".to_string(),
        "fatal: invalid gitfile format: /work/.git".to_string(),
        "fatal: no path in gitfile: /work/.git".to_string(),
        format!("fatal: gitfile does not point to a valid repository: {drive}/work/admin/.git"),
    ] {
        assert!(git_reason_means_no_repository(&reason), "{reason}");
    }
    // A damaged repository whose path contains the words stays damage.
    for reason in [
        "fatal: bad config line 1 in file /work/not a git repository/.git/config",
        "error: refs/heads/feat does not point to a valid object!",
    ] {
        assert!(!git_reason_means_no_repository(reason), "{reason}");
    }
}

#[test]
fn offline_partial_clone_fetch_is_not_object_damage() {
    // Git 2.43's exact text for an unreachable promisor remote. Its
    // transport line also matches the damage marker "Could not read", so
    // the order of the two checks is load-bearing.
    let offline = "fatal: unable to access 'https://example.invalid/r.git/': Could not resolve host: example.invalid\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\nfatal: could not fetch 2992d22562e72cc4b0de14ee1ba01e94999add3a from promisor remote\n";
    assert!(git_stderr_names_promisor_fetch_failure(offline));
    assert!(git_stderr_names_object_damage(offline));
    assert_eq!(promisor_fetch_repair(offline), PROMISOR_FETCH_REPAIR);
    // A transport ripr does not allow is not an unreachable remote (#21185).
    let refused = "fatal: transport 'file' not allowed\nfatal: could not fetch 2992d22562e72cc4b0de14ee1ba01e94999add3a from promisor remote\n";
    assert!(git_stderr_names_promisor_fetch_failure(refused));
    assert_eq!(promisor_fetch_repair(refused), PROMISOR_TRANSPORT_REPAIR);
    // A local read failure in a full clone stays object damage.
    let damaged = "error: Could not read 0123abc\nfatal: bad object HEAD\n";
    assert!(!git_stderr_names_promisor_fetch_failure(damaged));
    // The phrase outside a Git diagnostic line is not a fetch failure.
    assert!(!git_stderr_names_promisor_fetch_failure(
        "warning: branch from promisor remote cleanup\n"
    ));
}

#[test]
fn object_damage_hint_is_anchored_to_git_error_lines() {
    assert!(git_stderr_names_object_damage(
        "error: inflate: data stream error (incorrect header check)\n"
    ));
    assert!(git_stderr_names_object_damage("fatal: bad object HEAD\n"));
    assert!(git_stderr_names_object_damage(
        "error: refs/heads/feat does not point to a valid object!\nerror: Could not read 0123abc\nfatal: bad object HEAD\n"
    ));
    // A path or branch that contains the word is not damage.
    assert!(!git_stderr_names_object_damage(
        "fatal: ambiguous argument 'corrupt_input.rs': unknown revision\n"
    ));
    assert!(!git_stderr_names_object_damage(
        "warning: bad-object-fix is not a branch\n"
    ));
}

#[test]
fn outside_a_work_tree_names_the_missing_repository_not_a_missing_ref() -> std::io::Result<()> {
    // A root that is not a usable work tree fails every base, and the ref
    // messages send the user to `git fetch` or to a different
    // `--base`. Neither repair applies there: `git fetch` fails for the
    // same reason the base did. Reported against a plain directory, where
    // `--base origin/main` printed git's whole `--no-index` usage — 129
    // lines of it — with `ripr:` in front.
    //
    // The two fixtures are the two ways the probe establishes it, and
    // neither depends on where the temp directory happens to live: a bare
    // repository makes `--is-inside-work-tree` print `false`, and an
    // invalid gitfile makes it exit nonzero. A plain directory outside any
    // checkout takes the second path, so it is the second fixture's case.
    let bare = unique_fixture_root("no-work-tree-bare")?;
    run_git_checked(&bare, &["init", "--bare", "--quiet", "."])?;
    let gitfile = unique_fixture_root("no-work-tree-gitfile")?;
    fs::write(gitfile.join(".git"), "not a gitfile\n")?;

    for dir in [&bare, &gitfile] {
        // Assert the fixture before reading anything into the message: a
        // root that is a work tree would make this pass for another reason.
        let probe = crate::git::run_git_output_with_deadline(
            dir,
            &["rev-parse", "--is-inside-work-tree"],
            None,
        )
        .map_err(std::io::Error::other)?;
        assert!(
            !(probe.status.success() && String::from_utf8_lossy(&probe.stdout).trim() == "true"),
            "fixture {} is a work tree, so this test proves nothing",
            dir.display()
        );

        for base in [Some("origin/main"), None] {
            let err = load_diff(dir, base, None, None)
                .expect_err("expected an error outside a work tree");
            assert!(
                err.contains("not inside a Git work tree"),
                "expected the repository state to be named for {base:?} in {}, got: {err}",
                dir.display()
            );
            assert!(
                err.contains("the analysis did not run"),
                "expected the did-not-run boundary for {base:?} in {}, got: {err}",
                dir.display()
            );
            assert!(
                err.contains("--root <path>"),
                "expected the next action for {base:?} in {}, got: {err}",
                dir.display()
            );
            // Discriminators. The ref advice is wrong here, and so is git's
            // own text; neither may reach the user in this state.
            assert!(
                !err.contains("does not resolve to a commit") && !err.contains("git fetch"),
                "ref-repair advice must not be given for {base:?} in {}, got: {err}",
                dir.display()
            );
            assert!(
                !err.contains("could not resolve a default base"),
                "default-base search advice must not be given for {base:?} in {}, got: {err}",
                dir.display()
            );
            assert!(
                !err.contains("--no-index") && !err.contains("invalid gitfile"),
                "raw git output must not reach the user for {base:?} in {}, got: {err}",
                dir.display()
            );
        }
    }

    ignore_remove_dir_all(&bare);
    ignore_remove_dir_all(&gitfile);
    Ok(())
}

#[test]
fn parse_gitfile_gitdir_reads_lf_crlf_and_rejects_empty_or_invalid() {
    assert_eq!(parse_gitfile_gitdir("gitdir: vanished\n"), Some("vanished"));
    assert_eq!(
        parse_gitfile_gitdir("gitdir: vanished\r\n"),
        Some("vanished")
    );
    assert_eq!(
        parse_gitfile_gitdir("gitdir: vanished\nextra\n"),
        Some("vanished\nextra")
    );
    assert_eq!(
        parse_gitfile_gitdir("gitdir: /abs/path\n"),
        Some("/abs/path")
    );
    // Drive-letter spellings are assembled from parts: check-local-context
    // forbids a contiguous Windows path literal in tracked files.
    let drive = "C:";
    let windows_gitdir = format!(r"{drive}\ripr-gitdir-fixture\admin");
    let windows_gitfile = format!("gitdir: {windows_gitdir}\n");
    assert_eq!(
        parse_gitfile_gitdir(&windows_gitfile),
        Some(windows_gitdir.as_str())
    );
    // Git keeps spaces after the required `gitdir: ` prefix.
    assert_eq!(parse_gitfile_gitdir("gitdir:   \n"), Some("  "));
    assert_eq!(parse_gitfile_gitdir("not a gitfile\n"), None);
    assert_eq!(parse_gitfile_gitdir("gitdir:\n"), None);
    assert_eq!(parse_gitfile_gitdir("gitdir:vanished\n"), None);
    assert_eq!(parse_gitfile_gitdir("gitdir: vanished"), None);
    assert_eq!(parse_gitfile_gitdir("gitdir: \n"), None);
    assert_eq!(parse_gitfile_gitdir(""), None);
}

#[test]
fn missing_gitdir_target_message_is_disk_only() -> std::io::Result<()> {
    // Detection must not depend on Git having run or on a particular
    // stderr wording: a gitfile whose target is missing is enough.
    let root = unique_fixture_root("missing-gitdir-disk")?;
    fs::write(root.join(".git"), "gitdir: vanished-admin\n")?;
    let message = missing_gitdir_target_message(&root).unwrap_or_default();
    assert!(
        message.contains("git worktree repair") && message.contains("git submodule update --init"),
        "expected the missing-gitdir repair from the gitfile alone, got: {message}"
    );
    assert!(
        !message.contains("not inside a Git work tree"),
        "disk detection must not fall through to the work-tree message: {message}"
    );

    let plain = unique_fixture_root("missing-gitdir-disk-plain")?;
    assert!(
        missing_gitdir_target_message(&plain).is_none(),
        "a directory without a gitfile is not this case"
    );

    let no_space = unique_fixture_root("missing-gitdir-disk-no-space")?;
    fs::write(no_space.join(".git"), "gitdir:vanished\n")?;
    assert!(
        missing_gitdir_target_message(&no_space).is_none(),
        "a gitfile missing the required space after gitdir: is invalid, not missing"
    );

    let blocked = unique_fixture_root("missing-gitdir-disk-notadir")?;
    fs::write(blocked.join("blocker"), "not a directory")?;
    fs::write(blocked.join(".git"), "gitdir: blocker/nested\n")?;
    let blocked_message = missing_gitdir_target_message(&blocked).unwrap_or_default();
    assert!(
        blocked_message.contains("git worktree repair"),
        "a gitdir path blocked by a non-directory component is missing, got: {blocked_message}"
    );

    #[cfg(unix)]
    {
        let dangling = unique_fixture_root("missing-gitdir-disk-dangling")?;
        std::os::unix::fs::symlink("vanished-symlink-target", dangling.join("dangling-admin"))?;
        fs::write(dangling.join(".git"), "gitdir: dangling-admin\n")?;
        let dangling_message = missing_gitdir_target_message(&dangling).unwrap_or_default();
        assert!(
            dangling_message.contains("git worktree repair"),
            "a dangling gitdir symlink is missing, got: {dangling_message}"
        );
        ignore_remove_dir_all(&dangling);
    }

    ignore_remove_dir_all(&root);
    ignore_remove_dir_all(&plain);
    ignore_remove_dir_all(&no_space);
    ignore_remove_dir_all(&blocked);
    Ok(())
}

#[test]
fn missing_gitfile_gitdir_names_worktree_or_submodule_repair() -> std::io::Result<()> {
    // #6927: a checkout whose `.git` is a gitfile pointing at a vanished
    // gitdir is still a repository checkout. "run it from inside your
    // repository" is the wrong repair. Detection is on disk (`.git` is a
    // file, `gitdir:` target is missing), not Git's stderr wording.
    let relative = unique_fixture_root("missing-gitdir-rel")?;
    fs::write(relative.join(".git"), "gitdir: vanished-admin\n")?;

    let absolute = unique_fixture_root("missing-gitdir-abs")?;
    let missing_abs = unique_fixture_path("vanished-abs-admin");
    assert!(
        !missing_abs.exists(),
        "absolute gitdir fixture must not exist before the probe"
    );
    fs::write(
        absolute.join(".git"),
        format!("gitdir: {}\n", missing_abs.display()),
    )?;

    let crlf = unique_fixture_root("missing-gitdir-crlf")?;
    fs::write(crlf.join(".git"), "gitdir: vanished-crlf-admin\r\n")?;

    for dir in [&relative, &absolute, &crlf] {
        for base in [Some("origin/main"), None] {
            let err = load_diff(dir, base, None, None)
                .expect_err("expected a refusal when the gitfile gitdir target is missing");
            assert!(
                err.contains("gitdir") && err.contains("missing"),
                "expected the missing-gitdir cause for {base:?} in {}, got: {err}",
                dir.display()
            );
            assert!(
                err.contains("the analysis did not run"),
                "expected the did-not-run boundary for {base:?} in {}, got: {err}",
                dir.display()
            );
            assert!(
                err.contains("git worktree repair") && err.contains("git submodule update --init"),
                "expected the worktree/submodule repair for {base:?} in {}, got: {err}",
                dir.display()
            );
            assert!(
                !err.contains("not inside a Git work tree")
                    && !err.contains("Run from inside a repository"),
                "generic work-tree advice must not be given for a missing gitdir in {}, got: {err}",
                dir.display()
            );
            assert!(
                !err.contains("does not resolve to a commit") && !err.contains("git fetch"),
                "ref-repair advice must not be given for a missing gitdir in {}, got: {err}",
                dir.display()
            );
        }
    }

    // Absolute spelling must appear as written on this host (Windows
    // backslashes included), not as a POSIX rewrite.
    let abs_err = load_diff(&absolute, Some("origin/main"), None, None)
        .expect_err("absolute missing gitdir must refuse");
    let abs_shown = crate::terminal_text::terminal_safe(missing_abs.display().to_string());
    assert!(
        abs_err.contains(&abs_shown),
        "expected the native missing gitdir path `{abs_shown}` in: {abs_err}"
    );

    // Negative controls that do not depend on where the temp root lives:
    // an invalid gitfile, and a gitfile whose target exists, stay on the
    // work-tree message. A plain directory outside any checkout is the
    // same arm and is pinned by
    // `outside_a_work_tree_names_the_missing_repository_not_a_missing_ref`.
    let invalid = unique_fixture_root("missing-gitdir-invalid")?;
    fs::write(invalid.join(".git"), "not a gitfile\n")?;
    let no_space = unique_fixture_root("missing-gitdir-no-space")?;
    fs::write(no_space.join(".git"), "gitdir:vanished\n")?;
    let present_target = unique_fixture_root("missing-gitdir-present-target")?;
    let existing_admin = unique_fixture_root("existing-admin-not-git")?;
    fs::write(
        present_target.join(".git"),
        format!("gitdir: {}\n", existing_admin.display()),
    )?;

    for (dir, label) in [
        (&invalid, "invalid gitfile"),
        (
            &no_space,
            "gitfile missing the required space after gitdir:",
        ),
        (&present_target, "gitfile whose gitdir exists"),
    ] {
        let err = load_diff(dir, Some("origin/main"), None, None)
            .expect_err("expected a refusal outside a usable work tree");
        assert!(
            err.contains("not inside a Git work tree"),
            "{label} must keep the work-tree message, got: {err}"
        );
        assert!(
            !err.contains("git worktree repair") && !err.contains("git submodule update --init"),
            "{label} must not take the missing-gitdir repair, got: {err}"
        );
    }

    ignore_remove_dir_all(&relative);
    ignore_remove_dir_all(&absolute);
    ignore_remove_dir_all(&crlf);
    ignore_remove_dir_all(&invalid);
    ignore_remove_dir_all(&no_space);
    ignore_remove_dir_all(&present_target);
    ignore_remove_dir_all(&existing_admin);
    Ok(())
}

#[test]
fn resolve_default_base_commit_returns_the_ref_and_its_commit() -> std::io::Result<()> {
    // #2261 (RIPR-SPEC-0142 amendment): the combined export reports the
    // same base the candidate search picks and the exact commit the
    // analysis will diff against.
    let dir = unique_fixture_root("resolve-default-base-commit")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let expected = String::from_utf8(
        git_ref_output(&dir, "HEAD", None)
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "git HEAD was not resolved")
            })?
            .stdout,
    )
    .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?
    .trim()
    .to_string();

    let (base, commit) = resolve_default_base_commit(&dir, None).map_err(std::io::Error::other)?;
    assert_eq!(base, "main", "expected the local main fallback");
    assert_eq!(commit, expected, "expected HEAD's exact commit");

    // A workspace with no resolvable default base fails closed with the
    // named error instead of fabricating a commit identity. A repo whose
    // only branch is neither main nor master has no candidate in the
    // loader's default-base search order.
    let bare = unique_fixture_root("resolve-default-base-commit-empty")?;
    ignore_remove_dir_all(&bare);
    init_git_repo(&bare, "trunk")?;
    let err = resolve_default_base_commit(&bare, None)
        .expect_err("expected a named error when no default base resolves");
    assert!(
        err.contains("could not resolve a default base") && !err.contains("git_invocation_timeout"),
        "genuine absent candidates must report the completed search, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    ignore_remove_dir_all(&bare);
    Ok(())
}

#[test]
fn working_tree_probe_error_warning_names_both_failure_arms() {
    // #2074 review: the contracted phrasings are unit-testable without
    // capturing stderr.
    let spawn_err = working_tree_probe_error_warning("git could not be run: not a directory");
    assert!(spawn_err.contains("git could not be run"));
    assert!(spawn_err.contains("disclosure may be incomplete"));
    let exit_err = working_tree_probe_error_warning("git status exited with exit code: 128: fatal");
    assert!(exit_err.contains("git status exited with"));
}

#[test]
fn git_operation_probe_detects_rebase_merge_cherry_pick_and_revert_markers() -> std::io::Result<()>
{
    let dir = unique_fixture_root("git-operation-markers")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    for (marker, expected) in [
        ("rebase-merge", GitOperation::RebaseMerge),
        ("rebase-apply", GitOperation::RebaseApply),
        ("MERGE_HEAD", GitOperation::Merge),
        ("CHERRY_PICK_HEAD", GitOperation::CherryPick),
        ("REVERT_HEAD", GitOperation::Revert),
    ] {
        let marker_path = git_marker_path(&dir, marker)?;
        if marker.ends_with("-merge") || marker.ends_with("-apply") {
            fs::create_dir_all(&marker_path)?;
        } else {
            fs::write(&marker_path, "marker\n")?;
        }

        assert_eq!(
            git_operation_in_progress(&dir, None),
            Some(expected),
            "expected Git marker {marker} to be detected at {}",
            marker_path.display()
        );

        if marker_path.is_dir() {
            fs::remove_dir_all(&marker_path)?;
        } else {
            fs::remove_file(&marker_path)?;
        }
        assert_eq!(git_operation_in_progress(&dir, None), None);
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

/// Run git allowing a nonzero exit; the caller asserts the expected outcome.
fn git_status_code(dir: &Path, args: &[&str]) -> std::io::Result<Option<i32>> {
    Ok(Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_EDITOR", "true")
        .output()?
        .status
        .code())
}

/// Whether the installed Git can create a reftable repository (Git >= 2.45).
/// The gate is explicit: an unsupported Git prints the reason, and on a hosted
/// Linux runner (whose Git is >= 2.45) or with `RIPR_REQUIRE_REFTABLE=1` the
/// absence is a failure instead of a skip, so the required lane cannot pass
/// these tests by skipping them (#18030).
fn reftable_git_supported(probe: &Path) -> std::io::Result<bool> {
    fs::create_dir_all(probe)?;
    let code = git_status_code(probe, &["init", "-q", "--ref-format=reftable"])?;
    if code == Some(0) {
        return Ok(true);
    }
    let version = run_git_checked(probe, &["--version"]).unwrap_or_default();
    assert!(
        !reftable_required(),
        "reftable is required here (hosted Linux runner or RIPR_REQUIRE_REFTABLE) but `{version}` cannot init --ref-format=reftable"
    );
    eprintln!("SKIPPED reftable operation-marker test: `{version}` lacks reftable (needs >= 2.45)");
    Ok(false)
}

/// Whether a missing reftable Git must fail rather than skip.
fn reftable_required() -> bool {
    std::env::var_os("RIPR_REQUIRE_REFTABLE").is_some()
        || (cfg!(target_os = "linux") && std::env::var_os("GITHUB_ACTIONS").is_some())
}

/// A repository whose `side` and `main` branches both rewrite `f`, so each
/// operation below stops in a real conflict.
fn operation_conflict_repo(name: &str, reftable: bool) -> std::io::Result<PathBuf> {
    let dir = unique_fixture_root(name)?;
    // `files` is the default; `--ref-format` only exists on Git >= 2.45.
    let mut init = vec!["init", "-q", "--initial-branch=main"];
    if reftable {
        init.push("--ref-format=reftable");
    }
    run_git_checked(&dir, &init)?;
    run_git_checked(&dir, &["config", "user.email", "test@example.com"])?;
    run_git_checked(&dir, &["config", "user.name", "Test"])?;
    run_git_checked(&dir, &["config", "commit.gpgsign", "false"])?;
    for (branch, text) in [("base", "a\n"), ("side", "b\n"), ("main", "c\n")] {
        if branch == "side" {
            run_git_checked(&dir, &["checkout", "-q", "-b", "side", "HEAD"])?;
        }
        if branch == "main" {
            run_git_checked(&dir, &["checkout", "-q", "main"])?;
        }
        fs::write(dir.join("f"), text)?;
        run_git_checked(&dir, &["add", "f"])?;
        run_git_checked(&dir, &["commit", "-q", "-m", branch])?;
    }
    Ok(dir)
}

fn assert_operation_detected(
    reftable: bool,
    operation: &str,
    expected: GitOperation,
) -> std::io::Result<()> {
    let dir = operation_conflict_repo(&format!("git-op-{operation}-{reftable}"), reftable)?;
    let backend = run_git_checked(&dir, &["rev-parse", "--show-ref-format"]).unwrap_or_default();
    if reftable {
        assert_eq!(backend, "reftable");
    }
    assert_eq!(git_operation_in_progress(&dir, None), None, "clean repo");
    let stopped = match operation {
        "merge" => git_status_code(&dir, &["merge", "side"])?,
        "cherry-pick" => git_status_code(&dir, &["cherry-pick", "side"])?,
        "revert" => git_status_code(&dir, &["revert", "HEAD~1"])?,
        _ => {
            run_git_checked(&dir, &["checkout", "-q", "side"])?;
            git_status_code(&dir, &["rebase", "main"])?
        }
    };
    assert_eq!(stopped, Some(1), "{operation} must stop on a conflict");
    assert_eq!(git_operation_in_progress(&dir, None), Some(expected));
    let advisory = git_operation_advisory(&dir, None).unwrap_or_default();
    assert!(advisory.contains(&format!("mid-{operation}")), "{advisory}");
    let abort = if operation == "rebase" {
        "rebase"
    } else {
        operation
    };
    run_git_checked(&dir, &[abort, "--abort"])?;
    assert_eq!(git_operation_in_progress(&dir, None), None, "after abort");
    ignore_remove_dir_all(&dir);
    Ok(())
}

const OPERATIONS: [(&str, GitOperation); 4] = [
    ("rebase", GitOperation::RebaseMerge),
    ("merge", GitOperation::Merge),
    ("cherry-pick", GitOperation::CherryPick),
    ("revert", GitOperation::Revert),
];

#[test]
fn git_operation_probe_detects_real_conflicted_operations_under_files_backend()
-> std::io::Result<()> {
    for (operation, expected) in OPERATIONS {
        assert_operation_detected(false, operation, expected)?;
    }
    Ok(())
}

#[test]
fn git_operation_probe_detects_real_conflicted_operations_under_reftable_backend()
-> std::io::Result<()> {
    let probe = unique_fixture_root("git-op-reftable-gate")?;
    let supported = reftable_git_supported(&probe)?;
    ignore_remove_dir_all(&probe);
    if !supported {
        return Ok(());
    }
    for (operation, expected) in OPERATIONS {
        assert_operation_detected(true, operation, expected)?;
    }
    Ok(())
}

#[test]
fn git_operation_probe_is_silent_for_an_unrelated_conflict_free_repo() -> std::io::Result<()> {
    let dir = operation_conflict_repo("git-op-control", false)?;
    run_git_checked(&dir, &["checkout", "-q", "side"])?;
    run_git_checked(&dir, &["checkout", "-q", "main"])?;
    assert_eq!(git_operation_in_progress(&dir, None), None);
    assert_eq!(git_operation_advisory(&dir, None), None);
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn git_operation_probe_tells_git_am_from_an_apply_backend_rebase() -> std::io::Result<()> {
    // `git am` and `git rebase --apply` share `rebase-apply`; Git's own status
    // tells them apart by the `applying` / `rebasing` file inside it. Naming
    // an `am` a rebase sends the user to `git rebase --continue`, which Git
    // refuses while an `am` is in progress.
    let dir = unique_fixture_root("git-operation-am")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    let rebase_apply = git_marker_path(&dir, "rebase-apply")?;
    fs::create_dir_all(&rebase_apply)?;

    fs::write(rebase_apply.join("applying"), "")?;
    assert_eq!(
        git_operation_in_progress(&dir, None),
        Some(GitOperation::Am)
    );
    let advisory = git_operation_advisory(&dir, None).unwrap_or_default();
    assert!(advisory.contains("mid-am"), "{advisory}");
    assert!(advisory.contains("`git am --continue`"), "{advisory}");
    assert!(advisory.contains("`git am --abort`"), "{advisory}");
    assert!(!advisory.contains("rebase"), "{advisory}");

    fs::remove_file(rebase_apply.join("applying"))?;
    fs::write(rebase_apply.join("rebasing"), "")?;
    assert_eq!(
        git_operation_in_progress(&dir, None),
        Some(GitOperation::RebaseApply)
    );
    let advisory = git_operation_advisory(&dir, None).unwrap_or_default();
    assert!(advisory.contains("`git rebase --continue`"), "{advisory}");

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn git_operation_names_and_commands_match_each_operation() {
    for (operation, name, finish, abort) in [
        (
            GitOperation::RebaseMerge,
            "rebase",
            "git rebase --continue",
            "git rebase --abort",
        ),
        (
            GitOperation::RebaseApply,
            "rebase",
            "git rebase --continue",
            "git rebase --abort",
        ),
        (
            GitOperation::Am,
            "am",
            "git am --continue",
            "git am --abort",
        ),
        (
            GitOperation::Merge,
            "merge",
            "git merge --continue",
            "git merge --abort",
        ),
        (
            GitOperation::CherryPick,
            "cherry-pick",
            "git cherry-pick --continue",
            "git cherry-pick --abort",
        ),
        (
            GitOperation::Revert,
            "revert",
            "git revert --continue",
            "git revert --abort",
        ),
    ] {
        assert_eq!(operation.name_and_commands(), (name, finish, abort));
        assert!(git_operation_warning(operation).contains(&format!("mid-{name};")));
    }
}

#[test]
fn git_operation_warning_qualifies_head_and_conflict_markers() {
    let rebase_warning = git_operation_warning(GitOperation::RebaseMerge);
    assert!(rebase_warning.contains("mid-rebase"));
    assert!(rebase_warning.contains("HEAD may identify an ephemeral replay commit"));
    assert!(rebase_warning.contains("working tree may contain conflict markers"));
    assert!(rebase_warning.contains("Results may be distorted"));

    let merge_warning = git_operation_warning(GitOperation::Merge);
    assert!(merge_warning.contains("mid-merge"));
    assert!(!merge_warning.contains("ephemeral replay commit"));

    let revert_warning = git_operation_warning(GitOperation::Revert);
    assert!(revert_warning.contains("mid-revert"));
    assert!(!revert_warning.contains("ephemeral replay commit"));

    let cherry_pick_warning = git_operation_warning(GitOperation::CherryPick);
    assert!(cherry_pick_warning.contains("mid-cherry-pick"));
    assert!(!cherry_pick_warning.contains("ephemeral replay commit"));

    let revert_warning = git_operation_warning(GitOperation::Revert);
    assert!(revert_warning.contains("mid-revert"));
    assert!(!revert_warning.contains("ephemeral replay commit"));

    let am_warning = git_operation_warning(GitOperation::Am);
    assert!(am_warning.contains("mid-am"));
    assert!(am_warning.contains("ephemeral replay commit"));
}

fn git_marker_path(dir: &Path, marker: &str) -> std::io::Result<PathBuf> {
    let output =
        crate::git::run_git_output_with_deadline(dir, &["rev-parse", "--git-path", marker], None)
            .map_err(std::io::Error::other)?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "git rev-parse --git-path {marker} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(dir.join(path))
}

#[test]
fn working_tree_probe_distinguishes_error_from_clean() -> std::io::Result<()> {
    // A file (not a directory) as the probe root fails deterministically
    // on every host: spawn errors with "not a directory" (#2074). A plain
    // non-repo temp dir is NOT a portable error case — git walks up to a
    // parent repo when one exists.
    let file = unique_fixture_path("wt-probe-notdir");
    fs::write(&file, "not a directory\n")?;

    match working_tree_probe(&file) {
        WorkingTreeProbe::Error(reason) => {
            // The spawn-failure arm carries the contracted phrasing.
            assert!(
                reason.contains("git could not be run"),
                "unexpected probe error: {reason}"
            );
        }
        other => {
            return Err(std::io::Error::other(format!(
                "expected probe error for a file-as-root, got {other:?}"
            )));
        }
    }
    // The public fn still fails closed to false on a probe error.
    if working_tree_has_tracked_changes(&file, Some(WORKING_TREE_PROBE_DEADLINE)) {
        return Err(std::io::Error::other(
            "a failed probe must not report tracked changes",
        ));
    }
    // The Result form keeps the failure, so pilot can say the change is
    // unavailable instead of reading the tree as clean.
    if probe_working_tree_tracked_changes_within(&file, Some(WORKING_TREE_PROBE_DEADLINE)).is_ok() {
        return Err(std::io::Error::other(
            "a failed probe must surface as an error, not clean or dirty",
        ));
    }

    if let Ok(()) = fs::remove_file(&file) {}
    Ok(())
}

#[test]
fn tracked_change_detector_ignores_untracked_only_files() -> std::io::Result<()> {
    let dir = unique_fixture_root("tracked-change-untracked-only")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    fs::write(dir.join("scratch.rs"), "fn scratch() {}\n")?;

    if working_tree_has_tracked_changes(&dir, Some(WORKING_TREE_PROBE_DEADLINE)) {
        return Err(std::io::Error::other(
            "untracked-only files must not trigger tracked worktree disclosure",
        ));
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn tracked_change_detector_detects_tracked_edit() -> std::io::Result<()> {
    let dir = unique_fixture_root("tracked-change-edit")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    fs::write(dir.join("README"), "changed\n")?;

    if !working_tree_has_tracked_changes(&dir, Some(WORKING_TREE_PROBE_DEADLINE)) {
        return Err(std::io::Error::other(
            "tracked edits must trigger tracked worktree disclosure",
        ));
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

/// #19023: one probe says whether the tracked files on disk are the content
/// of a named commit. An uncommitted edit (unstaged or staged) and a checkout
/// of another commit both differ; a restored edit and an untracked file no
/// language adapter reads do not; an untracked source file is named
/// (#20354); a revision that is not a resolved id is never read as a match.
#[test]
fn worktree_commit_match_tells_the_head_commit_from_every_other_tracked_state()
-> std::io::Result<()> {
    let dir = unique_fixture_root("worktree-commit-match")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    let rev = |revision: &str| -> std::io::Result<String> {
        let out = git_ref_output(&dir, revision, None).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "revision was not resolved")
        })?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let first = rev("HEAD")?;
    fs::write(dir.join("README"), "second\n")?;
    run_git_checked(&dir, &["commit", "-am", "second"])?;
    let second = rev("HEAD")?;
    let every = languages_enabling(&[LanguageId::Rust, LanguageId::TypeScript, LanguageId::Python]);
    let rust = languages_enabling(&[LanguageId::Rust]);
    let probe = |commit: &str| worktree_tracked_content_matches_commit(&dir, commit, None, &every);
    let rust_only =
        |commit: &str| worktree_tracked_content_matches_commit(&dir, commit, None, &rust);

    assert_eq!(probe(&second), WorktreeCommitMatch::Matches);
    // The checkout is at `second`, so it is not the content of `first`.
    assert_eq!(probe(&first), WorktreeCommitMatch::Differs);

    // #20354: an untracked source file is evidence the commit does not hold.
    // A file no language adapter reads is not.
    fs::write(dir.join("scratch.txt"), "scratch\n")?;
    assert_eq!(probe(&second), WorktreeCommitMatch::Matches);
    fs::write(dir.join("scratch.rs"), "fn scratch() {}\n")?;
    assert_eq!(
        probe(&second),
        WorktreeCommitMatch::UntrackedEvidence {
            files: vec!["scratch.rs".to_string()],
            total: 1
        }
    );
    // A tracked difference is reported first, whatever is untracked.
    assert_eq!(probe(&first), WorktreeCommitMatch::Differs);
    fs::create_dir_all(dir.join("target/debug"))?;
    fs::write(dir.join("target/debug/built.rs"), "fn built() {}\n")?;
    for extra in ["a.rs", "b.rs", "c.py", "d.ts", "e.rs"] {
        fs::write(dir.join(extra), "\n")?;
    }
    assert_eq!(
        probe(&second),
        WorktreeCommitMatch::UntrackedEvidence {
            files: ["a.rs", "b.rs", "c.py", "d.ts", "e.rs"]
                .map(str::to_string)
                .to_vec(),
            total: 6
        }
    );
    // A file in a language this run did not enable is not read, so it is
    // not evidence: a Rust-only run names the Rust files alone.
    assert_eq!(
        rust_only(&second),
        WorktreeCommitMatch::UntrackedEvidence {
            files: ["a.rs", "b.rs", "e.rs", "scratch.rs"]
                .map(str::to_string)
                .to_vec(),
            total: 4
        }
    );
    for extra in ["a.rs", "b.rs", "e.rs", "scratch.rs"] {
        fs::remove_file(dir.join(extra))?;
    }
    assert_eq!(rust_only(&second), WorktreeCommitMatch::Matches);
    for extra in ["c.py", "d.ts"] {
        fs::remove_file(dir.join(extra))?;
    }
    assert_eq!(probe(&second), WorktreeCommitMatch::Matches);

    // What the Python and TypeScript adapters refuse is not evidence, with
    // or without an ignore rule: an installed environment, output and
    // dependency folders, a minified bundle.
    for refused in [
        ".venv/lib/installed.py",
        "build/lib/out.py",
        "vendor/dep/mod.py",
        "dist/bundle.js",
        "coverage/report.js",
        "web/app.min.js",
    ] {
        let path = dir.join(refused);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, "\n")?;
    }
    assert_eq!(probe(&second), WorktreeCommitMatch::Matches);
    for folder in [".venv", "build", "vendor", "dist", "coverage", "web"] {
        ignore_remove_dir_all(&dir.join(folder));
    }
    // A gitignored file in a folder merely named like a dependency folder is
    // still read by the walk, so it is still named.
    fs::create_dir_all(dir.join("tests/vendor"))?;
    fs::write(dir.join("tests/vendor/main.rs"), "\n")?;
    fs::write(dir.join(".git/info/exclude"), "tests/vendor/main.rs\n")?;
    assert_eq!(
        probe(&second),
        WorktreeCommitMatch::UntrackedEvidence {
            files: vec!["tests/vendor/main.rs".to_string()],
            total: 1
        }
    );
    ignore_remove_dir_all(&dir.join("tests"));
    // A link is not read as source, whether it points nowhere (an editor
    // lock) or at a file.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("nobody@nowhere.1", dir.join(".#lock.rs"))?;
        std::os::unix::fs::symlink("README", dir.join("linked.rs"))?;
        assert_eq!(probe(&second), WorktreeCommitMatch::Matches);
        fs::remove_file(dir.join(".#lock.rs"))?;
        fs::remove_file(dir.join("linked.rs"))?;
    }

    fs::write(dir.join("README"), "edited\n")?;
    assert_eq!(probe(&second), WorktreeCommitMatch::Differs);
    run_git_checked(&dir, &["add", "README"])?;
    assert_eq!(probe(&second), WorktreeCommitMatch::Differs);
    // Staged, then restored on disk only. The analyzer reads the disk, and
    // the disk is the commit's content again.
    fs::write(dir.join("README"), "second\n")?;
    assert_eq!(probe(&second), WorktreeCommitMatch::Matches);
    run_git_checked(&dir, &["reset", "--hard", &second])?;
    assert_eq!(probe(&second), WorktreeCommitMatch::Matches);

    // #19107: the comparison is bounded by the time the caller has left.
    // With none left, git is not started and the answer is "not verified",
    // on the same clean tree that matched just above and matches again with
    // time in hand.
    let spawns = crate::git::test_process_spawns();
    let out_of_time =
        worktree_tracked_content_matches_commit(&dir, &second, Some(Duration::ZERO), &every);
    assert!(
        matches!(
            &out_of_time,
            WorktreeCommitMatch::Unverified(reason) if reason.contains("ran out of time")
        ),
        "{out_of_time:?}"
    );
    assert_eq!(crate::git::test_process_spawns(), spawns);
    assert_eq!(
        worktree_tracked_content_matches_commit(
            &dir,
            &second,
            Some(Duration::from_mins(1)),
            &every
        ),
        WorktreeCommitMatch::Matches
    );

    for unresolved in ["HEAD", "--output=README", "abc123", ""] {
        assert!(
            matches!(probe(unresolved), WorktreeCommitMatch::Unverified(_)),
            "{unresolved:?} is not a resolved commit id"
        );
    }
    let absent = "0".repeat(40);
    assert!(matches!(probe(&absent), WorktreeCommitMatch::Unverified(_)));
    let outside = unique_fixture_root("worktree-commit-match-no-repo")?;
    ignore_remove_dir_all(&outside);
    fs::create_dir_all(&outside)?;
    assert!(matches!(
        worktree_tracked_content_matches_commit(&outside, &second, None, &every),
        WorktreeCommitMatch::Unverified(_)
    ));

    ignore_remove_dir_all(&outside);
    ignore_remove_dir_all(&dir);
    Ok(())
}

/// #19665: under `core.autocrlf=true` (the Windows Git default) git warns on
/// stderr that an edited LF file will be converted. The probe must still read
/// the edit as a difference, and a CRLF or LF restore as a match, instead of
/// turning the warning into Unverified.
#[test]
fn worktree_commit_match_reads_through_autocrlf_conversion_warnings() -> std::io::Result<()> {
    let dir = unique_fixture_root("worktree-commit-match-autocrlf")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["config", "core.autocrlf", "true"])?;
    fs::write(dir.join("README"), "second\n")?;
    run_git_checked(&dir, &["commit", "-am", "second"])?;
    let out = git_ref_output(&dir, "HEAD", None).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "HEAD was not resolved")
    })?;
    let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let probe = || {
        worktree_tracked_content_matches_commit(
            &dir,
            &head,
            None,
            &languages_enabling(&[LanguageId::Rust]),
        )
    };

    fs::write(dir.join("README"), "edited\n")?;
    // The fixture reaches the warning path: plain git reports it on stderr.
    let warned = crate::git::run_git_output_with_deadline(
        &dir,
        &["diff", "--quiet", &head, "--", "."],
        None,
    )
    .map_err(|err| std::io::Error::other(err.to_string()))?;
    assert!(
        String::from_utf8_lossy(&warned.stderr).contains("CRLF"),
        "fixture must make git warn about CRLF conversion"
    );
    assert_eq!(probe(), WorktreeCommitMatch::Differs);

    fs::write(dir.join("README"), "second\r\n")?;
    assert_eq!(probe(), WorktreeCommitMatch::Matches);
    fs::write(dir.join("README"), "second\n")?;
    assert_eq!(probe(), WorktreeCommitMatch::Matches);
    ignore_remove_dir_all(&dir);
    Ok(())
}

/// RIPR-SPEC-0116 amendment: the dirty-tree default counts a staged or
/// unstaged edit of any tracked file, and no untracked file, routed or
/// not: the working-tree diff cannot contain an untracked file.
#[test]
fn uncommitted_change_detector_counts_tracked_edits_not_untracked_files() -> std::io::Result<()> {
    let dir = unique_fixture_root("uncommitted-change-detector")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    let dirty = |label: &str, expected: bool| -> std::io::Result<()> {
        if working_tree_has_uncommitted_changes(&dir, None) == expected {
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "{label}: expected dirty={expected}"
            )))
        }
    };
    dirty("clean tree", false)?;
    fs::write(dir.join("notes.txt"), "scratch\n")?;
    dirty("untracked file no adapter reads", false)?;
    fs::create_dir_all(dir.join("tests/nested"))?;
    fs::write(dir.join("tests/nested/new.rs"), "#[test]\nfn t() {}\n")?;
    dirty("untracked routed file in an untracked directory", false)?;
    fs::write(dir.join("README"), "changed\n")?;
    dirty("tracked edit beside an untracked routed file", true)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn porcelain_z_records_decide_dirtiness_without_misreading_rename_sources() {
    assert!(!porcelain_z_has_uncommitted_source_work(b""));
    assert!(!porcelain_z_has_uncommitted_source_work(b"?? notes.txt\0"));
    assert!(!porcelain_z_has_uncommitted_source_work(b"?? src/new.rs\0"));
    assert!(porcelain_z_has_uncommitted_source_work(b"A  src/new.rs\0"));
    assert!(porcelain_z_has_uncommitted_source_work(b" M README\0"));
    // A rename record is a tracked change; its second NUL field (the
    // old path) is never parsed as a record of its own.
    assert!(porcelain_z_has_uncommitted_source_work(
        b"R  new.txt\0?? old.txt\0"
    ));
}

#[test]
fn tracked_change_detector_ignores_parent_repo_changes_outside_root() -> std::io::Result<()> {
    let dir = unique_fixture_root("tracked-change-parent-dirty")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    let nested = dir.join("nested-workspace");
    fs::create_dir_all(&nested)?;
    fs::write(dir.join("README"), "changed outside nested root\n")?;

    if working_tree_has_tracked_changes(&nested, Some(WORKING_TREE_PROBE_DEADLINE)) {
        return Err(std::io::Error::other(
            "tracked edits outside the requested root must not trigger tracked worktree disclosure",
        ));
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn zero_deadline_diff_load_fails_with_the_named_timeout_error() -> std::io::Result<()> {
    // #2303: a deadline that cannot be met fails before spawning with the
    // named, matchable typed `git_invocation_timeout` error — the kind the
    // LSP refresh path converts into a committed limited snapshot.
    let dir = unique_fixture_root("load-diff-zero-deadline")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let public = load_diff(&dir, Some("HEAD"), None, Some(Duration::ZERO))
        .expect_err("a zero deadline must fail the diff load");
    let err = load_diff_core(&dir, Some("HEAD"), None, Some(Duration::ZERO))
        .expect_err("a zero deadline must fail the typed diff load");
    assert_eq!(
        err.to_string(),
        public,
        "public Display must stay byte-identical"
    );
    assert!(
        err.is_git_invocation_timeout(),
        "expected the typed git_invocation_timeout error, got: {err}"
    );
    let lookalike = CoreError::message(err.to_string());
    assert!(
        !lookalike.is_git_invocation_timeout(),
        "re-wrapping the Display as Message must not recover the typed kind"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn zero_deadline_default_base_diff_load_fails_closed() -> std::io::Result<()> {
    // #2613: the CLI's default-base path must pass its deadline through
    // candidate resolution instead of silently falling back to an
    // unbounded Git probe or fabricating a base.
    let dir = unique_fixture_root("load-diff-default-base-zero-deadline")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    let result = load_diff(&dir, None, None, Some(Duration::ZERO));
    let err = result.expect_err("a zero deadline must fail default-base resolution");
    // #6956: the stalled probe reports its timeout; only a genuinely
    // unanswered probe keeps the default-base error.
    assert!(
        err.contains("git_invocation_timeout"),
        "a zero deadline is a timeout, not a missing ref, got: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn zero_deadline_base_probes_fail_closed_instead_of_hanging() -> std::io::Result<()> {
    // #2303: probe-path timeouts degrade to the same fail-closed states
    // as an unresolvable ref — never to a fabricated base or commit.
    let dir = unique_fixture_root("probe-zero-deadline")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;

    assert_eq!(
        resolve_base_commit(&dir, Some("HEAD"), Some(Duration::ZERO)),
        None
    );
    let err = resolve_default_base_commit(&dir, Some(Duration::ZERO))
        .expect_err("a zero-deadline default-base search must fail closed");
    assert!(
        err.contains("git_invocation_timeout") && err.contains("symbolic-ref"),
        "expected the unanswered default-branch probe, got: {err}"
    );

    // The same workspace resolves normally without a deadline, proving
    // the failure above is the deadline, not the fixture.
    assert!(
        resolve_base_commit(&dir, Some("HEAD"), None).is_some(),
        "unbounded probe must resolve HEAD in the same repo"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn base_branch_for_head_skips_branch_whose_short_name_is_also_a_tag() -> std::io::Result<()> {
    let dir = unique_fixture_root("base-branch-tag-collision")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "trunk")?;
    run_git_checked(&dir, &["commit", "--allow-empty", "-m", "second"])?;
    run_git_checked(&dir, &["branch", "shadowed", "HEAD~1"])?;
    run_git_checked(&dir, &["tag", "shadowed", "HEAD~1"])?;
    run_git_checked(&dir, &["branch", "usable", "HEAD~1"])?;
    run_git_checked(&dir, &["checkout", "trunk"])?;

    let chosen = base_branch_for_head(&dir, None)
        .map_err(|error| std::io::Error::other(format!("git must answer: {error:?}")))?;
    assert_eq!(
        chosen,
        Some(("usable".to_string(), 1)),
        "a branch shadowed by a tag of the same name must be skipped like show-ref did"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn base_branch_for_head_finds_nearest_branch_among_many_without_main() -> std::io::Result<()> {
    let dir = unique_fixture_root("base-branch-many-no-main")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "trunk")?;
    for index in 0..50 {
        run_git_checked(
            &dir,
            &["commit", "--allow-empty", "-m", &format!("layer-{index}")],
        )?;
        run_git_checked(&dir, &["branch", &format!("decoy{index:02}")])?;
        run_git_checked(&dir, &["checkout", "trunk"])?;
    }
    run_git_checked(&dir, &["commit", "--allow-empty", "-m", "pre-tip"])?;
    run_git_checked(&dir, &["branch", "anearest", "HEAD"])?;
    run_git_checked(&dir, &["commit", "--allow-empty", "-m", "tip"])?;

    let chosen = base_branch_for_head(&dir, None)
        .map_err(|error| std::io::Error::other(format!("git must answer: {error:?}")))?;
    assert_eq!(
        chosen,
        Some(("anearest".to_string(), 1)),
        "the one-commit branch must win over dozens of older decoys"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn no_default_base_step_zero_git_deadline_fails_closed_against_answered_control()
-> Result<(), String> {
    let dir =
        unique_fixture_root("no-default-base-step-deadline").map_err(|error| error.to_string())?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "trunk").map_err(|error| error.to_string())?;
    for index in 0..4 {
        run_git_checked(&dir, &["branch", &format!("peer{index}")])
            .map_err(|error| error.to_string())?;
    }
    run_git_checked(&dir, &["checkout", "trunk"]).map_err(|error| error.to_string())?;
    run_git_checked(&dir, &["commit", "--allow-empty", "-m", "tip"]).map_err(|e| e.to_string())?;

    assert_eq!(
        no_default_base_step(&dir, Some(Duration::ZERO)),
        NoDefaultBaseStep::Unknown,
        "a zero git deadline must not recommend a peer branch"
    );
    match no_default_base_step(&dir, None) {
        NoDefaultBaseStep::OtherBranch { name, commits }
            if name.starts_with("peer") && commits == 1 => {}
        other => {
            return Err(format!(
                "without a deadline a peer branch one commit behind HEAD must be found, got {other:?}"
            ));
        }
    }
    ignore_remove_dir_all(&dir);
    Ok(())
}

/// An expired deadline is no answer: never "no branch" and never "not
/// shallow". The unexpired calls are the answered controls.
#[test]
fn doctor_base_probes_keep_an_unanswered_git_apart_from_no() -> Result<(), String> {
    let dir = unique_fixture_root("doctor-unanswered").map_err(|error| error.to_string())?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "trunk").map_err(|error| error.to_string())?;
    let expired = Some(Duration::ZERO);
    let expired_answers = (
        shallow_probe(&dir, expired).is_ok(),
        base_branch_for_head(&dir, expired).is_ok(),
        base_branches(&dir, expired, REFUSAL_BRANCH_CAP).answered,
        no_default_base_step(&dir, expired),
    );
    let answered = (
        matches!(shallow_probe(&dir, None), Ok(false)),
        matches!(base_branch_for_head(&dir, None), Ok(None)),
        base_branches(&dir, None, REFUSAL_BRANCH_CAP).answered,
        no_default_base_step(&dir, None),
    );
    ignore_remove_dir_all(&dir);
    if expired_answers != (false, false, false, NoDefaultBaseStep::Unknown) {
        return Err(format!("expired deadline: {expired_answers:?}"));
    }
    if answered != (true, true, true, NoDefaultBaseStep::FirstCommit) {
        return Err(format!("answered controls: {answered:?}"));
    }
    Ok(())
}
