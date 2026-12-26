#![cfg(not(ripr_lib_test_skip = "output"))]
use std::path::{Path, PathBuf};

use super::{
    CheckoutAnchor, display_path, display_path_for_host, display_path_on, display_path_text,
    human_path_text, prose_path_text, repository_display_path, repository_relative_path_text_on,
    same_output_leaf,
};

#[test]
fn display_path_folds_a_canonical_windows_root_and_keeps_unix_text() {
    let drive = "F:";
    let canonical = format!(r"\\?\{drive}\work\repo");
    assert_eq!(
        display_path_for_host(&canonical, true),
        format!("{drive}/work/repo")
    );
    assert_eq!(
        display_path_for_host(r"\\?\UNC\server\share\repo", true),
        "//server/share/repo"
    );
    // No plain spelling: unified but not folded.
    assert_eq!(
        display_path_for_host(r"\\?\Volume{0}\repo", true),
        "//?/Volume{0}/repo"
    );
    // Unix: `\` is a filename byte; text is slash-unified as before and
    // never folded.
    assert_eq!(
        display_path_for_host(&canonical, false),
        format!("//?/{drive}/work/repo")
    );
    assert_eq!(
        display_path_for_host("tests/test_x.py", false),
        "tests/test_x.py"
    );
    assert_eq!(
        display_path_for_host(r"tests\test_x.py", true),
        "tests/test_x.py"
    );
}

#[test]
fn human_path_text_uses_one_separator_and_drops_verbatim_prefix_on_windows() {
    // `check-local-context` forbids drive-letter path literals, so the
    // Windows shapes are assembled from parts.
    let drive = "F:";
    assert_eq!(
        human_path_text(&format!(r"{drive}/Temp/demo\ripr.toml"), true),
        format!("{drive}/Temp/demo/ripr.toml")
    );
    assert_eq!(
        human_path_text(&format!(r"\\?\{drive}\code\target\debug\ripr.exe"), true),
        format!("{drive}/code/target/debug/ripr.exe")
    );
    assert_eq!(human_path_text(r".\Cargo.toml", true), "./Cargo.toml");
    // #8754: a UNC verbatim prefix has the plain spelling `\\server\share`,
    // so it folds like the drive-letter form; a volume GUID has no plain
    // spelling and stays exactly as given.
    assert_eq!(
        human_path_text(r"\\?\UNC\server\share\ripr.exe", true),
        r"//server/share/ripr.exe"
    );
    assert_eq!(
        human_path_text(r"\\?\Volume{1}\x", true),
        r"\\?\Volume{1}\x"
    );
}

#[test]
fn human_path_text_keeps_unix_backslash_filenames() {
    assert_eq!(
        human_path_text(r"/tmp/odd\name/ripr.toml", false),
        r"/tmp/odd\name/ripr.toml"
    );
    let verbatim = format!(r"\\?\{}\x", "F:");
    assert_eq!(human_path_text(&verbatim, false), verbatim);
}

// #7882: human path text is not the stable-path percent codec. These
// host-explicit controls also run on Linux, without claiming native
// Windows filesystem or command execution.
#[test]
fn repair_path_display_preserves_literal_percent_on_both_hosts() {
    let drive = "F:";
    let verbatim = format!(r"\\?\{drive}\repo 100%\target/ripr\attempt.json");
    assert_eq!(
        human_path_text(&verbatim, true),
        format!("{drive}/repo 100%/target/ripr/attempt.json")
    );
    assert_eq!(human_path_text(&verbatim, false), verbatim);
    let unix = r"/tmp/repo 100%\literal/attempt.json";
    assert_eq!(human_path_text(unix, false), unix);
    // #8754: the UNC verbatim form folds to its plain spelling with the
    // literal `%` intact (this renderer is not the percent codec); a
    // volume GUID has no plain spelling and stays exactly as given.
    assert_eq!(
        human_path_text(r"\\?\UNC\server\share 100%", true),
        "//server/share 100%"
    );
    assert_eq!(
        human_path_text(r"\\?\Volume{1}\100%", true),
        r"\\?\Volume{1}\100%"
    );
}

#[test]
fn display_path_normalizes_backslashes() {
    // A backslash is a separator on Windows and a file-name byte, spelled
    // `%5C`, on Unix (#15908); the host-explicit form folds it anywhere.
    let expected = if cfg!(unix) { "a%5Cb%5Cc" } else { "a/b/c" };
    assert_eq!(display_path(Path::new("a\\b\\c")), expected);
    assert_eq!(display_path_on(Path::new("a\\b\\c"), true), "a/b/c");
}

#[test]
fn prose_path_text_keeps_one_line_and_ordinary_paths() {
    assert_eq!(prose_path_text("src/lib.rs"), "src/lib.rs");
    assert_eq!(prose_path_text("src/a\\b.rs"), "src/a\\b.rs");
    assert_eq!(
        prose_path_text("src/x\n```\necho forged\r\t.rs"),
        "src/x\\n```\\necho forged\\r\\t.rs"
    );
    assert!(!prose_path_text("a\nb\rc").contains(['\n', '\r']));
}

#[test]
fn display_path_text_normalizes_backslashes() {
    assert_eq!(display_path_text("a\\b\\c"), "a/b/c");
}

#[test]
fn display_path_preserves_forward_slashes() {
    assert_eq!(display_path(Path::new("a/b/c")), "a/b/c");
}

#[test]
fn repository_display_path_ignores_root_spelling() {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/work"));
    let spellings = [
        (
            Path::new(".").to_path_buf(),
            Path::new("./src/lib.rs").to_path_buf(),
        ),
        (
            Path::new("./").to_path_buf(),
            Path::new("./src/lib.rs").to_path_buf(),
        ),
        (cwd.clone(), cwd.join("src/lib.rs")),
    ];
    for (root, file) in spellings {
        assert_eq!(
            repository_display_path(&root, &file),
            "src/lib.rs",
            "root {} file {}",
            root.display(),
            file.display()
        );
    }
}

#[test]
fn repository_display_path_keeps_relative_root_prefix() {
    // A relative root names a subdirectory of the invoking directory, so
    // its prefix is part of the checkout-relative path.
    assert_eq!(
        repository_display_path(Path::new("crates/app"), Path::new("crates/app/src/lib.rs")),
        "crates/app/src/lib.rs"
    );
}

#[test]
fn anchored_display_path_names_the_file_from_the_checkout_top_level() {
    // A member root two levels below the top level, in every spelling a
    // CI step or a developer uses: absolute, `.` from inside the member,
    // a relative path with a `..` detour, and `..` from a sibling.
    let member = CheckoutAnchor::below_top_level(PathBuf::from("crates/app"));
    let absolute = std::env::temp_dir().join("ripr-anchor").join("crates/app");
    let spellings = [
        (absolute.clone(), absolute.join("src/lib.rs")),
        (PathBuf::from("."), PathBuf::from("./src/lib.rs")),
        (
            PathBuf::from("crates/../crates/app"),
            PathBuf::from("crates/../crates/app/src/lib.rs"),
        ),
        (PathBuf::from("../app"), PathBuf::from("../app/src/lib.rs")),
    ];
    for (root, file) in &spellings {
        assert_eq!(
            member.display_path(root, file),
            "crates/app/src/lib.rs",
            "root {} file {}",
            root.display(),
            file.display()
        );
    }
    // Without an anchor the same spellings keep the root-relative
    // rendering (the pre-anchor behavior), so the anchor is what moves
    // them: an absolute member root used to annotate `src/lib.rs`.
    assert_eq!(
        CheckoutAnchor::unknown().display_path(&absolute, &absolute.join("src/lib.rs")),
        "src/lib.rs"
    );
    assert_eq!(
        CheckoutAnchor::unknown().display_path(
            Path::new("crates/../crates/app"),
            Path::new("crates/../crates/app/src/lib.rs")
        ),
        "crates/../crates/app/src/lib.rs"
    );
    // The top level itself anchors with an empty prefix: unchanged text.
    let top = CheckoutAnchor::below_top_level(PathBuf::new());
    assert_eq!(
        top.display_path(Path::new("."), Path::new("./src/lib.rs")),
        "src/lib.rs"
    );
    assert_eq!(
        top.display_path(Path::new("crates/app"), Path::new("crates/app/src/lib.rs")),
        "src/lib.rs"
    );
}

#[test]
fn anchored_paths_never_climb_or_invent_a_location() {
    let member = CheckoutAnchor::below_top_level(PathBuf::from("crates/app"));
    // A plain relative file that does not repeat the root's spelling is
    // root-relative (the preview-language convention): it joins under
    // the prefix whatever the root spelling.
    for root in ["crates/app", ".", "/checkout/crates/app"] {
        assert_eq!(
            member.display_path(Path::new(root), Path::new("src/app.py")),
            "crates/app/src/app.py",
            "root {root}"
        );
    }
    // A `..` remainder keeps the unanchored spelling instead of being
    // joined under the prefix.
    assert_eq!(
        member.display_path(Path::new("."), Path::new("./../escape.rs")),
        repository_display_path(Path::new("."), Path::new("./../escape.rs"))
    );
    // The root itself is not a file under it.
    assert_eq!(
        member.display_path(Path::new("."), Path::new(".")),
        repository_display_path(Path::new("."), Path::new("."))
    );
    // Root-relative seam files join under the prefix; climbing or
    // rooted paths stay as given.
    assert_eq!(
        member.root_relative_path(Path::new("src/lib.rs")),
        PathBuf::from("crates/app/src/lib.rs")
    );
    assert_eq!(
        member.root_relative_path(Path::new("../x.rs")),
        PathBuf::from("../x.rs")
    );
    assert_eq!(
        CheckoutAnchor::unknown().root_relative_path(Path::new("src/lib.rs")),
        PathBuf::from("src/lib.rs")
    );
}

#[test]
fn checkout_anchor_discovers_a_member_root_below_the_git_top_level() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock: {err}"))?
        .as_nanos();
    let top = std::env::temp_dir().join(format!("ripr-anchor-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&top).map_err(|err| format!("mkdir: {err}"))?;
    // A root that does not exist cannot be placed: no invented prefix.
    assert_eq!(
        CheckoutAnchor::discover(&top.join("missing")),
        CheckoutAnchor::unknown()
    );
    crate::git::run_git(&top, &["init", "-q", "repo"]).map_err(|err| format!("git init: {err}"))?;
    let repo = top.join("repo");
    let repo_member = repo.join("crates").join("app");
    std::fs::create_dir_all(&repo_member).map_err(|err| format!("mkdir: {err}"))?;
    // A root Git ignores (a scratch fixture under `target/`) is not part
    // of the checkout: it keeps the root-relative spelling.
    std::fs::write(repo.join(".gitignore"), "target/\n")
        .map_err(|err| format!("write .gitignore: {err}"))?;
    let ignored_member = repo.join("target").join("fx");
    std::fs::create_dir_all(&ignored_member).map_err(|err| format!("mkdir: {err}"))?;
    let at_member = CheckoutAnchor::discover(&repo_member);
    let at_top = CheckoutAnchor::discover(&repo);
    let at_ignored = CheckoutAnchor::discover(&ignored_member);
    let _ = std::fs::remove_dir_all(&top);
    assert_eq!(at_ignored, CheckoutAnchor::unknown());
    assert_eq!(
        at_member,
        CheckoutAnchor::below_top_level(PathBuf::from("crates").join("app"))
    );
    assert_eq!(at_top, CheckoutAnchor::below_top_level(PathBuf::new()));
    assert_eq!(
        at_member.display_path(&repo_member, &repo_member.join("src/lib.rs")),
        "crates/app/src/lib.rs"
    );
    Ok(())
}

#[test]
fn same_output_leaf_collapses_dot_and_parent_components() {
    assert!(same_output_leaf(
        Path::new("./policy-history.json"),
        Path::new("policy-history.json")
    ));
    assert!(same_output_leaf(
        Path::new("reports/../ledger.json"),
        Path::new("ledger.json")
    ));
    assert!(!same_output_leaf(
        Path::new("ledger.json"),
        Path::new("ledger.jsonl")
    ));
}

#[test]
fn same_output_leaf_keeps_unresolved_relative_parents() {
    assert!(!same_output_leaf(
        Path::new("../report.json"),
        Path::new("report.json")
    ));
    assert!(!same_output_leaf(
        Path::new("../../report.json"),
        Path::new("../report.json")
    ));
    assert!(same_output_leaf(
        Path::new("reports/../../report.json"),
        Path::new("../report.json")
    ));
    assert!(same_output_leaf(
        Path::new("../reports/../report.json"),
        Path::new("../report.json")
    ));
}

#[test]
fn same_output_leaf_uses_native_separator_identity() {
    assert_eq!(
        same_output_leaf(
            Path::new(r"reports\history.json"),
            Path::new("reports/history.json")
        ),
        cfg!(windows)
    );
}

#[cfg(windows)]
#[test]
fn same_output_leaf_keeps_drive_relative_parents_and_root_prefixes() {
    let drive = "F:";
    assert!(!same_output_leaf(
        Path::new(&format!("{drive}../report.json")),
        Path::new(&format!("{drive}report.json"))
    ));
    assert!(same_output_leaf(
        Path::new(&format!("{drive}/../report.json")),
        Path::new(&format!("{drive}/report.json"))
    ));
    assert!(!same_output_leaf(
        Path::new(&format!("{drive}report.json")),
        Path::new(&format!("{drive}/report.json"))
    ));
}

#[test]
fn relative_path_text_strips_an_exact_unix_prefix() {
    assert_eq!(
        repository_relative_path_text_on(Path::new("/repo"), Path::new("/repo/src/lib.rs"), false),
        "src/lib.rs"
    );
    // A relative file is already root-relative: identity.
    assert_eq!(
        repository_relative_path_text_on(Path::new("/repo"), Path::new("src/lib.rs"), false),
        "src/lib.rs"
    );
}

#[test]
fn relative_path_text_tolerates_verbatim_and_case_drift_on_windows() {
    // `check-local-context` forbids drive-letter path literals, so the
    // Windows shapes are assembled from parts.
    let drive = "F:";
    let root_text = format!(r"{drive}\repo");
    let root = Path::new(&root_text);
    // The observed #5254 shape: canonicalized file, plain root.
    let verbatim_text = format!(r"\\?\{drive}\repo\src\lib.rs");
    let verbatim = Path::new(&verbatim_text);
    assert_eq!(
        repository_relative_path_text_on(root, verbatim, true),
        "src/lib.rs"
    );
    // Drift in either direction, with mixed separators.
    let verbatim_root_text = format!(r"\\?\{drive}\repo");
    let verbatim_root = Path::new(&verbatim_root_text);
    let plain_text = format!(r"{drive}/repo/src/lib.rs");
    let plain = Path::new(&plain_text);
    assert_eq!(
        repository_relative_path_text_on(verbatim_root, plain, true),
        "src/lib.rs"
    );
    // Identical spellings strip on every host (fast path where the
    // host parses prefixes, slow path elsewhere).
    let same_text = format!(r"{drive}\repo\src\lib.rs");
    assert_eq!(
        repository_relative_path_text_on(root, Path::new(&same_text), true),
        "src/lib.rs"
    );
    // Case drift matches, and the remainder keeps the file's spelling.
    let upper_text = format!(r"{drive}\REPO\SRC\lib.rs");
    let upper_file = Path::new(&upper_text);
    assert_eq!(
        repository_relative_path_text_on(root, upper_file, true),
        "SRC/lib.rs"
    );
    // Verbatim UNC matches plain UNC.
    assert_eq!(
        repository_relative_path_text_on(
            Path::new(r"\\server\share\dir"),
            Path::new(r"\\?\UNC\server\share\dir\f.rs"),
            true
        ),
        "f.rs"
    );
    // `%` in the remainder keeps the shared stable escaping.
    let percent_text = format!(r"{drive}\repo\100%.rs");
    assert_eq!(
        repository_relative_path_text_on(root, Path::new(&percent_text), true),
        "100%25.rs"
    );
}

#[test]
fn relative_path_text_falls_back_to_the_full_spelling() {
    let drive = "F:";
    let root_text = format!(r"{drive}\repo");
    let root = Path::new(&root_text);
    // Segment-wise: `repo` never matches `repo2`.
    let sibling_text = format!(r"{drive}\repo2\f.rs");
    assert_eq!(
        repository_relative_path_text_on(root, Path::new(&sibling_text), true),
        format!(r"{drive}/repo2/f.rs")
    );
    // A different drive is not under the root.
    let other = "G:";
    let other_text = format!(r"{other}\repo\f.rs");
    assert_eq!(
        repository_relative_path_text_on(root, Path::new(&other_text), true),
        format!(r"{other}/repo/f.rs")
    );
    // A relative root keeps the file's spelling.
    assert_eq!(
        repository_relative_path_text_on(Path::new("repo"), Path::new("repo/f.rs"), true),
        "repo/f.rs"
    );
    // No empty remainder: file == root keeps the full spelling.
    assert_eq!(
        repository_relative_path_text_on(root, root, true),
        format!(r"{drive}/repo")
    );
    // Case drift is significant off Windows.
    assert_eq!(
        repository_relative_path_text_on(Path::new("/repo"), Path::new("/REPO/f.rs"), false),
        "/REPO/f.rs"
    );
    // A relative file keeps its spelling even when its first segments
    // collide with a UNC server/share: rootedness is verified on both
    // sides, not just the root.
    assert_eq!(
        repository_relative_path_text_on(
            Path::new(r"\\server\share"),
            Path::new("server/share/src/lib.rs"),
            true
        ),
        "server/share/src/lib.rs"
    );
}

#[test]
fn relative_path_text_rejects_a_parent_escape() {
    // `strip_prefix` is lexical: the remainder can name a path above
    // the root. Such a file is not under the root, so it keeps the
    // full spelling instead of serving a `..` escape on the wire.
    assert_eq!(
        repository_relative_path_text_on(
            Path::new("/repo"),
            Path::new("/repo/../outside.rs"),
            false
        ),
        "/repo/../outside.rs"
    );
    // A non-leading parent still escapes.
    assert_eq!(
        repository_relative_path_text_on(
            Path::new("/repo"),
            Path::new("/repo/a/../../outside.rs"),
            false
        ),
        "/repo/a/../../outside.rs"
    );
    // Same rule through the Windows slow path (assembled parts: no
    // drive-letter literals in the tree).
    let drive = "F:";
    let root_text = format!(r"{drive}\repo");
    let root = Path::new(&root_text);
    let escape_text = format!(r"{drive}\repo\..\outside.rs");
    assert_eq!(
        repository_relative_path_text_on(root, Path::new(&escape_text), true),
        format!(r"{drive}/repo/../outside.rs")
    );
}

#[test]
fn relative_path_text_keeps_drive_relative_roots() {
    // `X:foo` is drive-relative on Windows, not rooted: the root is
    // not absolute, so the file keeps its spelling.
    let drive = "F:";
    let root_text = format!(r"{drive}repo");
    let file_text = format!(r"{drive}repo/file.rs");
    assert_eq!(
        repository_relative_path_text_on(Path::new(&root_text), Path::new(&file_text), true),
        format!(r"{drive}repo/file.rs")
    );
}

/// Native verification through the production entry point: on Windows a
/// verbatim producer path strips against a plain root via the real
/// host-native `Path` parsing, not just the emulated-text matrix.
#[cfg(windows)]
#[test]
fn relative_path_text_strips_verbatim_producer_paths_natively_on_windows() {
    let drive = "F:";
    let root_text = format!(r"{drive}\repo");
    let verbatim_text = format!(r"\\?\{drive}\repo\src\lib.rs");
    assert_eq!(
        super::repository_relative_path_text(Path::new(&root_text), Path::new(&verbatim_text)),
        "src/lib.rs"
    );
}

/// The Unix-native counterpart: a verbatim-looking spelling is an
/// ordinary filename there, so the production entry point keeps it.
#[cfg(unix)]
#[test]
fn relative_path_text_keeps_verbatim_spellings_natively_on_unix() {
    let drive = "F:";
    let root_text = "/repo".to_string();
    let verbatim_looking = format!(r"\\?\{drive}\repo\src\lib.rs");
    assert_eq!(
        super::repository_relative_path_text(Path::new(&root_text), Path::new(&verbatim_looking)),
        // A backslash is a file-name byte here, spelled `%5C` (#15908).
        verbatim_looking.replace('\\', "%5C")
    );
}

#[test]
fn case_insensitive_posix_host_strips_root_across_case_drift() {
    use super::repository_relative_path_text_with as with;
    let root = Path::new("/Srv/dev/Repo");
    let file = Path::new("/srv/dev/repo/Src/lib.rs");
    // macOS-style host: case drift strips; remainder keeps file spelling.
    assert_eq!(with(root, file, false, true), "Src/lib.rs");
    // Linux-style host: unchanged, falls back to the full spelling.
    assert_eq!(with(root, file, false, false), "/srv/dev/repo/Src/lib.rs");
    // Exact spelling strips on both.
    let exact = Path::new("/Srv/dev/Repo/src/lib.rs");
    assert_eq!(with(root, exact, false, true), "src/lib.rs");
    assert_eq!(with(root, exact, false, false), "src/lib.rs");
    // Escapes and non-prefixes stay refused even when folding.
    let escape = Path::new("/srv/dev/repo/../outside.rs");
    assert_eq!(
        with(root, escape, false, true),
        "/srv/dev/repo/../outside.rs"
    );
    let sibling = Path::new("/srv/dev/repository/x.rs");
    assert_eq!(with(root, sibling, false, true), "/srv/dev/repository/x.rs");
    assert_eq!(
        with(root, Path::new("/srv/dev/repo"), false, true),
        "/srv/dev/repo"
    );
}

#[test]
fn invocation_directory_below_root_rewrites_only_the_dot_slash_form() {
    use super::relative_to_invocation_dir as rel;
    assert_eq!(
        rel("./crates/core/src/lib.rs", 1),
        "../crates/core/src/lib.rs"
    );
    assert_eq!(rel("./a.rs", 2), "../../a.rs");
    // At the root, and for files outside the root, the text is unchanged.
    assert_eq!(rel("./a.rs", 0), "./a.rs");
    assert_eq!(rel("/elsewhere/a.rs", 1), "/elsewhere/a.rs");
}

/// #20823: a printed `cd` starts from the directory `ripr` ran in.
#[test]
fn run_dir_is_spelled_from_the_invocation_directory() {
    use super::run_dir_from;
    let from = |below: &str, dir: &str| run_dir_from(Path::new(below), dir);
    assert_eq!(from("packages/b", "packages/b"), None);
    assert_eq!(from("packages/b", "packages/a").as_deref(), Some("../a"));
    assert_eq!(from("packages/b/src", "packages/b").as_deref(), Some(".."));
    assert_eq!(from("packages", "packages/b/web").as_deref(), Some("b/web"));
    // The root itself, for a root-level package.
    assert_eq!(from("docs/img", "").as_deref(), Some("../.."));
    // Whole names are compared, not text prefixes.
    assert_eq!(from("pack", "packages/a").as_deref(), Some("../packages/a"));
}

/// `normalize_output_leaf` keeps a relative leading `..` chain (#19173).
#[test]
fn normalize_output_leaf_keeps_a_leading_parent_chain() {
    assert_eq!(
        super::normalize_output_leaf(Path::new("../..")),
        PathBuf::from("../..")
    );
}

#[test]
fn line_break_names_respell_only_file_names_where_they_stand_as_names() {
    let root = Path::new("/repo");
    let mut names = super::LineBreakNames::default();
    names.add_path(root, Path::new("/repo/src/a\nb.rs"));
    names.add_path(root, Path::new("/repo/src/plain.rs"));
    // A name with only whitespace before its break, and one with no extension.
    names.add_path(root, Path::new("/repo/src/\n- x.rs"));
    names.add_path(root, Path::new("/repo/rows\n- one"));
    assert_eq!(
        names.keep_on_one_line(
            "File: ./src/a\nb.rs:3\nonly `a\nb.rs`\nrows\n- one\n- x.rs\nextra\nb.rsx data\nb.rs\n"
                .to_string()
        ),
        "File: ./src/a\\nb.rs:3\nonly `a\\nb.rs`\nrows\n- one\n- x.rs\nextra\nb.rsx data\nb.rs\n"
    );
}

#[test]
fn name_sites_keep_overlapping_and_repeated_names_on_one_line() {
    let text = "see d/a\nb.rs/c\nd.rs, then (c\nd.rs) and a\nb.rs\n";
    let mut sites = super::NameSites::in_text(text);
    assert!(sites.any());
    sites.note_path("top/d/a\nb.rs/c\nd.rs");
    assert_eq!(
        sites.kept_on_one_line(),
        "see d/a\\nb.rs/c\\nd.rs, then (c\\nd.rs) and a\\nb.rs\n"
    );
    // A percent sign is spelled `%25` in the stable form of a path.
    let stable = "at src/50%25\nb.rs:1\n";
    let mut sites = super::NameSites::in_text(stable);
    sites.note_path("src/50%\nb.rs");
    assert_eq!(sites.kept_on_one_line(), "at src/50%25\\nb.rs:1\n");
    assert!(!super::NameSites::in_text("one row").any());
}
