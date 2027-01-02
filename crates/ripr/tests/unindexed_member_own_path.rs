//! Production-path witness for #14260 and #14116: in draft mode a workspace
//! member outside the index that reaches its own files through `#[path]` or
//! `include!` does not switch placement off for the indexed package, and one
//! that mounts an indexed file withholds placement from that file only. Every
//! shape whose reach cannot be bounded (the #10149 doubt) still switches it
//! off. Static evidence only: the native runs recorded on the issues are the
//! execution proof.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const SUPPORT: &str = "pub fn value() -> u32 {\n    7\n}\n";
const OWN_PATH: &str = "#[path = \"../support.rs\"]\nmod support;\n";

/// The finding for `app`'s changed `x * 4` (was `x * 3`). `tool` is a member
/// that does not depend on `app`, so a draft index leaves it out; `files` are
/// written under `tool/`. `app/src/par.rs` holds a private foreign glob that
/// is confined to its own module only while placement is available;
/// `app/src/helper.rs` is a plain module a member may mount instead.
fn finding(mode: Mode, files: &[(&str, &str)]) -> Result<Finding, String> {
    finding_with_links(mode, files, &[])
}

/// [`finding`] plus symbolic links `(path under tool/, target under the
/// workspace root)`, which only Unix can create.
fn finding_with_links(
    mode: Mode,
    files: &[(&str, &str)],
    links: &[(&str, &str)],
) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-unindexed-member-own-path-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        let parent = path
            .parent()
            .ok_or_else(|| format!("no parent: {}", path.display()))?;
        std::fs::create_dir_all(parent).map_err(|error| format!("dir {path:?}: {error}"))?;
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\", \"tool\"]\nexclude = [\"rayon\"]\nresolver = \"2\"\n",
    )?;
    // A path dependency outside the workspace: ripr does not index it, and
    // it is not the registry `rayon`.
    write(
        "rayon/Cargo.toml",
        "[package]\nname = \"rayon\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write(
        "rayon/src/lib.rs",
        "pub mod prelude {\n    pub struct Unrelated;\n}\n",
    )?;
    write(
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nrayon = { path = \"../rayon\" }\n",
    )?;
    write(
        "app/src/lib.rs",
        "mod par;\nmod suite;\nmod helper;\npub fn weight(x: u32) -> u32 {\n    x * 4\n}\n",
    )?;
    write("app/src/helper.rs", "pub fn helper() -> u32 {\n    1\n}\n")?;
    write(
        "app/src/par.rs",
        "use rayon::prelude::*;\n\npub fn noop() {}\n",
    )?;
    write(
        "app/src/suite.rs",
        // `vec!` is a name the glob can bind; a glob cannot rebind the
        // bare `assert_eq!` (#16060).
        "#[test]\nfn weighs() {\n    let _ = vec![0u8];\n    assert_eq!(crate::weight(4), 16);\n}\n",
    )?;
    write(
        "tool/Cargo.toml",
        "[package]\nname = \"tool\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )?;
    for (path, text) in files {
        write(&format!("tool/{path}"), text)?;
    }
    // On Windows the body always returns, so clippy sees a loop that never
    // loops; on Unix it iterates every link. The cfg split is intentional.
    #[cfg_attr(
        not(unix),
        expect(
            clippy::never_loop,
            reason = "the cfg(not(unix)) body always returns, so the loop only iterates on Unix"
        )
    )]
    for (link, target) in links {
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join(target), root.join("tool").join(link))
            .map_err(|error| format!("link {link}: {error}"))?;
        #[cfg(not(unix))]
        return Err(format!("symlink {link} -> {target} needs Unix"));
    }
    let diff = "diff --git a/app/src/lib.rs b/app/src/lib.rs\nindex 0000000..1111111 100644\n--- a/app/src/lib.rs\n+++ b/app/src/lib.rs\n@@ -3,4 +3,4 @@\n mod helper;\n pub fn weight(x: u32) -> u32 {\n-    x * 3\n+    x * 4\n }\n";
    write("diff.patch", diff)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    output
        .findings
        .into_iter()
        .find(|finding| {
            finding.probe.location.line == 5 && finding.probe.expression.contains("x * 4")
        })
        .ok_or_else(|| "no finding for the changed `x * 4`".to_string())
}

fn refusals(finding: &Finding) -> Vec<&str> {
    finding
        .evidence
        .iter()
        .map(String::as_str)
        .filter(|line| line.starts_with("assertion not credited: "))
        .collect()
}

fn assert_credited(label: &str, found: &Finding) {
    assert_eq!(
        found.class,
        ExposureClass::Exposed,
        "{label}: {:?}",
        found.evidence
    );
    assert_eq!(refusals(found), Vec::<&str>::new(), "{label}");
}

/// Placement is off, or `app/src/par.rs` itself is mounted, so the glob in
/// that module of `app` blocks credit.
fn assert_withheld(label: &str, found: &Finding) {
    assert_ne!(found.class, ExposureClass::Exposed, "{label}");
    let refusals = refusals(found);
    assert_eq!(refusals.len(), 1, "{label}: {:?}", found.evidence);
    assert!(
        refusals[0].contains("`use rayon::prelude::*;` at app/src/par.rs:1 glob-imports"),
        "{label}: {refusals:?}"
    );
}

#[test]
fn a_member_reaching_its_own_file_through_path_keeps_draft_placement() -> Result<(), String> {
    // Control: the same member with the default module layout.
    let plain = [
        ("src/lib.rs", "mod support;\n"),
        ("src/support.rs", SUPPORT),
    ];
    assert_credited("plain mod, draft", &finding(Mode::Draft, &plain)?);

    let own = [("src/lib.rs", OWN_PATH), ("support.rs", SUPPORT)];
    assert_credited("own #[path], draft", &finding(Mode::Draft, &own)?);
    // Ready indexes `tool` and already agreed.
    assert_credited("own #[path], ready", &finding(Mode::Ready, &own)?);

    // An ordinary `cfg_attr` and a `std::path` import are not a path override.
    let benign = [
        (
            "src/lib.rs",
            "use std::path::PathBuf;\n#[cfg_attr(test, derive(Debug))]\nstruct Kept(PathBuf);\n#[path = \"../support.rs\"]\nmod support;\n",
        ),
        ("support.rs", SUPPORT),
    ];
    assert_credited("benign cfg_attr, draft", &finding(Mode::Draft, &benign)?);

    // A chain of own files, and a `build.rs` root, are still own files.
    let chain = [
        ("src/lib.rs", OWN_PATH),
        ("support.rs", "#[path = \"deep/leaf.rs\"]\nmod leaf;\n"),
        ("deep/leaf.rs", SUPPORT),
        (
            "build.rs",
            "#[path = \"support.rs\"]\nmod support;\nfn main() {}\n",
        ),
    ];
    assert_credited("own #[path] chain, draft", &finding(Mode::Draft, &chain)?);

    // An item of an inline module: below `src/store/` for a crate root, and
    // below `src/log/api/` for `src/log.rs` (#23569).
    let nested = [
        (
            "src/lib.rs",
            "mod log;\npub mod store {\n    #[path = \"general/handle.rs\"]\n    mod handle;\n}\n",
        ),
        ("src/store/general/handle.rs", SUPPORT),
        (
            "src/log.rs",
            "mod api {\n    #[path = \"line.rs\"]\n    mod line;\n}\n",
        ),
        ("src/log/api/line.rs", SUPPORT),
    ];
    assert_credited("nested #[path], draft", &finding(Mode::Draft, &nested)?);

    // Explicit target paths are crate roots, not followed files: many of them
    // must not exhaust the walk's budget of path-named files.
    let mut manifest =
        String::from("[package]\nname = \"tool\"\nversion = \"0.0.0\"\nedition = \"2021\"\n");
    let names = (0..70).map(|index| format!("t{index}")).collect::<Vec<_>>();
    for name in &names {
        manifest.push_str(&format!(
            "\n[[test]]\nname = \"{name}\"\npath = \"checks/{name}.rs\"\n"
        ));
    }
    let mut many: Vec<(String, String)> = vec![
        ("Cargo.toml".to_string(), manifest),
        ("src/lib.rs".to_string(), OWN_PATH.to_string()),
        ("support.rs".to_string(), SUPPORT.to_string()),
    ];
    many.extend(names.iter().map(|name| {
        (
            format!("checks/{name}.rs"),
            "#[test]\nfn ok() {}\n".to_string(),
        )
    }));
    let many = many
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    assert_credited("70 explicit targets, draft", &finding(Mode::Draft, &many)?);

    // A manifest root is resolved from the member, never from the process's
    // working directory (the test runs from `crates/ripr`, which has its
    // own `src/lib.rs`).
    let declared = [
        (
            "Cargo.toml",
            "[package]\nname = \"tool\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n",
        ),
        ("src/lib.rs", "mod support;\n"),
        ("src/support.rs", SUPPORT),
    ];
    assert_credited(
        "declared lib path, draft",
        &finding(Mode::Draft, &declared)?,
    );

    // An `include!` of the member's own file is the member's own source.
    let include = [
        ("src/lib.rs", "include!(\"../support.rs\");\n"),
        ("support.rs", SUPPORT),
    ];
    assert_credited("own include!, draft", &finding(Mode::Draft, &include)?);

    // The member is read whole, so a long chain of its own path-named files
    // stays inside it.
    let names = (0..70)
        .map(|index| format!("p{index}.rs"))
        .collect::<Vec<_>>();
    let mut chain: Vec<(String, String)> = vec![
        ("src/lib.rs".to_string(), OWN_PATH.to_string()),
        (
            "support.rs".to_string(),
            format!("#[path = \"{}\"]\nmod hop;\n", names[0]),
        ),
    ];
    for (index, name) in names.iter().enumerate() {
        let body = match names.get(index + 1) {
            Some(next) => format!("#[path = \"{next}\"]\nmod hop;\n"),
            None => SUPPORT.to_string(),
        };
        chain.push((name.clone(), body));
    }
    let chain = chain
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    assert_credited("long own path chain, draft", &finding(Mode::Draft, &chain)?);
    Ok(())
}

#[test]
fn a_member_that_may_compile_an_indexed_file_still_withholds_draft_placement() -> Result<(), String>
{
    let lib = |text: &'static str| [("src/lib.rs", text), ("support.rs", SUPPORT)];
    let cases: [(&str, Vec<(&str, &str)>); 19] = [
        (
            "path leaves the member",
            lib("#[path = \"../../app/src/par.rs\"]\nmod par;\n").to_vec(),
        ),
        ("path target is missing", vec![("src/lib.rs", OWN_PATH)]),
        (
            "own file carries include!",
            vec![
                ("src/lib.rs", OWN_PATH),
                ("support.rs", "include!(\"../app/src/par.rs\");\n"),
            ],
        ),
        (
            "own file's path leaves the member",
            vec![
                ("src/lib.rs", OWN_PATH),
                ("support.rs", "#[path = \"../app/src/par.rs\"]\nmod par;\n"),
            ],
        ),
        (
            "path nested in an inline module",
            lib("mod inner {\n    #[path = \"../support.rs\"]\n    mod support;\n}\n").to_vec(),
        ),
        (
            "path below an inline module that has its own",
            vec![
                (
                    "src/lib.rs",
                    "#[path = \"deep\"]\nmod inner {\n    #[path = \"leaf.rs\"]\n    mod leaf;\n}\n",
                ),
                ("src/deep/leaf.rs", SUPPORT),
            ],
        ),
        (
            "path is not a plain literal",
            lib("#[path = concat!(\"../\", \"support.rs\")]\nmod support;\n").to_vec(),
        ),
        (
            "own file declares a default child that mounts a file",
            vec![
                ("src/lib.rs", OWN_PATH),
                ("support.rs", "mod child;\n"),
                ("child.rs", "include!(\"../app/src/par.rs\");\n"),
            ],
        ),
        (
            "own file's cfg_attr introduces a path",
            vec![
                ("src/lib.rs", OWN_PATH),
                (
                    "support.rs",
                    "#[cfg_attr(test, path = \"../app/src/par.rs\")]\nmod par;\n",
                ),
            ],
        ),
        (
            "own file's raw-identifier path",
            vec![
                ("src/lib.rs", OWN_PATH),
                (
                    "support.rs",
                    "#[r#path = \"../app/src/par.rs\"]\nmod par;\n",
                ),
            ],
        ),
        (
            "own path beside a default child that mounts a file",
            vec![
                (
                    "src/lib.rs",
                    "#[path = \"../support.rs\"]\nmod support;\nmod child;\n",
                ),
                ("support.rs", SUPPORT),
                (
                    "src/child.rs",
                    "#[path = \"../../app/src/par.rs\"]\nmod par;\n",
                ),
            ],
        ),
        (
            "own path beside an auto-discovered binary that mounts a file",
            vec![
                ("src/lib.rs", OWN_PATH),
                ("support.rs", SUPPORT),
                (
                    "src/bin/other.rs",
                    "#[path = \"../../../app/src/par.rs\"]\nmod par;\n",
                ),
            ],
        ),
        (
            "inner path attribute",
            lib("#![path = \"../support.rs\"]\n").to_vec(),
        ),
        (
            "include! leaves the member",
            lib("include!(\"../../app/src/helper.rs\");\n").to_vec(),
        ),
        (
            "include! is not one literal",
            lib("include!(concat!(\"../\", \"support.rs\"));\n").to_vec(),
        ),
        (
            "included file names a path",
            vec![
                ("src/lib.rs", "include!(\"../support.rs\");\n"),
                ("support.rs", "#[path = \"deep/leaf.rs\"]\nmod leaf;\n"),
                ("deep/leaf.rs", SUPPORT),
            ],
        ),
        (
            "manifest root leaves the member",
            vec![
                (
                    "Cargo.toml",
                    "[package]\nname = \"tool\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\npath = \"../app/src/par.rs\"\n",
                ),
                ("src/unused.rs", SUPPORT),
            ],
        ),
        (
            "path names a non-Rust member file that mounts",
            vec![
                ("src/lib.rs", "#[path = \"../mount.inc\"]\nmod mount;\n"),
                ("mount.inc", "#[path = \"../app/src/par.rs\"]\nmod par;\n"),
            ],
        ),
        (
            "mounted file declares a module",
            lib("#[path = \"../../app/src/lib.rs\"]\nmod app;\n").to_vec(),
        ),
    ];
    for (label, files) in cases {
        assert_withheld(label, &finding(Mode::Draft, &files)?);
    }

    Ok(())
}

#[cfg(unix)]
#[test]
fn a_crate_root_linked_to_an_indexed_file_withholds_draft_placement() -> Result<(), String> {
    let files = [("src/lib.rs", OWN_PATH), ("support.rs", SUPPORT)];
    let found = finding_with_links(Mode::Draft, &files, &[("src/main.rs", "app/src/par.rs")])?;
    assert_withheld("root symlinked to an indexed file", &found);
    Ok(())
}

/// gitoxide links every crate's `LICENSE-MIT` to the workspace's copy. Rust
/// compiles nothing through such a link, so the member's sources still bound
/// what it mounts. A linked directory may hold sources under another name.
#[cfg(unix)]
#[test]
fn a_linked_licence_file_keeps_draft_placement() -> Result<(), String> {
    let files = [
        ("src/lib.rs", OWN_PATH),
        ("support.rs", SUPPORT),
        ("../LICENSE-MIT", "MIT\n"),
    ];
    let found = finding_with_links(Mode::Draft, &files, &[("LICENSE-MIT", "LICENSE-MIT")])?;
    assert_credited("licence linked to a file outside the member", &found);
    let found = finding_with_links(Mode::Draft, &files, &[("LICENSE-MIT", "Cargo.toml")])?;
    assert_withheld("a manifest under another name", &found);
    let found = finding_with_links(Mode::Draft, &files, &[("shared", "app/src")])?;
    assert_withheld("linked source directory", &found);
    let found = finding_with_links(Mode::Draft, &files, &[("LICENSE-MIT", "missing")])?;
    assert_withheld("dangling link", &found);
    // The link is followed when something names it.
    let mounts = [("src/lib.rs", "#[path = \"../par.txt\"]\nmod par;\n")];
    let found = finding_with_links(Mode::Draft, &mounts, &[("par.txt", "app/src/par.rs")])?;
    assert_withheld("a linked file mounted by path", &found);
    Ok(())
}

/// #14116: a member that mounts one indexed file withholds placement from
/// that file only. The glob in `app/src/par.rs` stays confined to its module
/// while the member mounts `app/src/helper.rs`, and blocks credit again when
/// the mounted file is `par.rs` itself.
#[test]
fn a_member_mounting_one_indexed_file_keeps_placement_for_the_others() -> Result<(), String> {
    let mounts_helper = [(
        "src/lib.rs",
        "#[path = \"../../app/src/helper.rs\"]\nmod helper;\n",
    )];
    assert_credited(
        "mounts helper.rs, draft",
        &finding(Mode::Draft, &mounts_helper)?,
    );
    let nested = [
        ("src/lib.rs", "mod inner;\n"),
        (
            "src/inner.rs",
            "#[path = \"../../app/src/helper.rs\"]\nmod helper;\n",
        ),
    ];
    assert_credited(
        "child mounts helper.rs, draft",
        &finding(Mode::Draft, &nested)?,
    );
    let mounts_par = [(
        "src/lib.rs",
        "#[path = \"../../app/src/par.rs\"]\nmod par;\n",
    )];
    assert_withheld("mounts par.rs, draft", &finding(Mode::Draft, &mounts_par)?);
    // The same from an inline module (#23569): the literal starts below
    // `src/inner/`, or below `src/deep/inner/` for `src/deep.rs`.
    let nested =
        |file: &str| format!("mod inner {{\n    #[path = \"{file}\"]\n    mod used;\n}}\n");
    for (name, credited) in [("helper", true), ("par", false)] {
        let from_root = nested(&format!("../../../app/src/{name}.rs"));
        let from_child = nested(&format!("../../../../app/src/{name}.rs"));
        for (label, files) in [
            (
                "crate root",
                vec![
                    ("src/lib.rs", from_root.as_str()),
                    ("src/inner/kept.rs", ""),
                ],
            ),
            (
                "child file",
                vec![
                    ("src/lib.rs", "mod deep;\n"),
                    ("src/deep.rs", from_child.as_str()),
                    ("src/deep/inner/kept.rs", ""),
                ],
            ),
        ] {
            let label = format!("{label} mounts {name}.rs from an inline module");
            let found = finding(Mode::Draft, &files)?;
            if credited {
                assert_credited(&label, &found);
            } else {
                assert_withheld(&label, &found);
            }
        }
    }
    Ok(())
}
