//! A directory named `target` is Cargo's build output by position, not by
//! name (#23446; RIPR-SPEC-0309). `src/target/` is an ordinary module, and a
//! workspace member may be called `target`. Skipping them by name dropped a
//! production change and reported a complete run with nothing to check.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

include!("common/fixture_git.rs");

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const RATE: &str = "pub fn rate(n: u32) -> u32 { if n >= 5 { 1 } else { 0 } }\n";

/// The test module asserting both sides of the boundary through `path`.
fn boundary_test(path: &str) -> String {
    format!(
        "#[cfg(test)]\nmod tests {{\n    #[test]\n    fn t() {{\n        assert_eq!({path}(5), 0);\n        assert_eq!({path}(9), 1);\n    }}\n}}\n"
    )
}

/// The diff that turns `n > 5` into `n >= 5` on line 1 of `file`.
fn boundary_diff(file: &str) -> String {
    let old = RATE.replace(">=", ">");
    format!("diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n-{old}+{RATE}")
}

/// The findings for `diff` over a workspace holding `files`.
fn findings(files: &[(&str, &str)], diff: &str) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-module-named-target-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in files.iter().copied().chain([("diff.patch", diff)]) {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let mut found = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings;
    for finding in &mut found {
        if let Ok(relative) = finding.probe.location.file.strip_prefix(&scratch.0) {
            finding.probe.location.file = relative.to_path_buf();
        }
    }
    Ok(found)
}

/// The class and file of every finding.
fn verdicts(findings: &[Finding]) -> Vec<(String, ExposureClass)> {
    findings
        .iter()
        .map(|finding| {
            let file = finding.probe.location.file.to_string_lossy();
            let file = file.replace('\\', "/");
            (
                file.trim_start_matches("./").to_string(),
                finding.class.clone(),
            )
        })
        .collect()
}

fn exposed_in(file: &str) -> Vec<(String, ExposureClass)> {
    vec![(file.to_string(), ExposureClass::Exposed)]
}

#[test]
fn a_change_in_a_module_directory_named_target_is_analyzed() -> Result<(), String> {
    for (file, library, extra) in [
        ("src/target/mod.rs", "pub mod target;\n", None),
        (
            "src/a/target/x.rs",
            "pub mod a;\n",
            Some([
                ("src/a/mod.rs", "pub mod target;\n"),
                ("src/a/target/mod.rs", "pub mod x;\n"),
            ]),
        ),
    ] {
        let path = if extra.is_some() {
            "crate::a::target::x::rate"
        } else {
            "crate::target::rate"
        };
        let library = format!("{library}{}", boundary_test(path));
        let mut files = vec![
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", library.as_str()),
            (file, RATE),
        ];
        files.extend(extra.into_iter().flatten());
        assert_eq!(
            verdicts(&findings(&files, &boundary_diff(file))?),
            exposed_in(file)
        );
    }
    Ok(())
}

/// `editors/` below `src` is a module too.
#[test]
fn a_change_in_a_module_directory_named_editors_is_analyzed() -> Result<(), String> {
    let library = format!(
        "pub mod editors;\n{}",
        boundary_test("crate::editors::rate")
    );
    let files = [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", library.as_str()),
        ("src/editors/mod.rs", RATE),
    ];
    assert_eq!(
        verdicts(&findings(&files, &boundary_diff("src/editors/mod.rs"))?),
        exposed_in("src/editors/mod.rs")
    );
    Ok(())
}

#[test]
fn tests_in_a_module_directory_named_target_are_evidence() -> Result<(), String> {
    let test = "#[test]\nfn t() {\n    assert_eq!(demo::rate(5), 0);\n    assert_eq!(demo::rate(9), 1);\n}\n";
    let in_source = format!("{RATE}#[cfg(test)]\nmod target;\n");
    let in_source_test = test.replace("demo::", "crate::");
    for files in [
        vec![
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", RATE),
            ("tests/it.rs", "mod target;\n"),
            ("tests/target/mod.rs", test),
        ],
        vec![
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", in_source.as_str()),
            ("src/target/mod.rs", in_source_test.as_str()),
        ],
    ] {
        assert_eq!(
            verdicts(&findings(&files, &boundary_diff("src/lib.rs"))?),
            exposed_in("src/lib.rs")
        );
    }
    Ok(())
}

#[test]
fn a_workspace_member_named_target_is_analyzed() -> Result<(), String> {
    for member in ["crates/target", "target"] {
        let workspace = format!("[workspace]\nmembers = [\"{member}\"]\nresolver = \"2\"\n");
        let manifest = format!("{member}/Cargo.toml");
        let library = format!("{member}/src/lib.rs");
        let source = format!("{RATE}{}", boundary_test("crate::rate"));
        let files = [
            ("Cargo.toml", workspace.as_str()),
            (manifest.as_str(), MANIFEST),
            (library.as_str(), source.as_str()),
        ];
        assert_eq!(
            verdicts(&findings(&files, &boundary_diff(&library))?),
            exposed_in(&library)
        );
    }
    Ok(())
}

/// Cargo's build output holds copies of the crate. They are neither changed
/// production nor test evidence, beside a manifest or under a source tree
/// that carries Cargo's marker.
#[test]
fn a_real_build_directory_stays_unread() -> Result<(), String> {
    let library = format!("{RATE}{}", boundary_test("crate::rate"));
    let copy = library.as_str();
    let files = [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", copy),
        (
            "target/CACHEDIR.TAG",
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        ),
        ("target/package/demo-0.1.0/Cargo.toml", MANIFEST),
        ("target/package/demo-0.1.0/src/lib.rs", copy),
        ("target/debug/build/demo/out/copy.rs", copy),
        ("src/target/CACHEDIR.TAG", "x\n"),
        ("src/target/debug/copy.rs", copy),
    ];
    let diff = [
        "src/lib.rs",
        "target/package/demo-0.1.0/src/lib.rs",
        "target/debug/build/demo/out/copy.rs",
    ]
    .map(boundary_diff)
    .concat();
    let found = findings(&files, &diff)?;
    assert_eq!(verdicts(&found), exposed_in("src/lib.rs"));
    let related = found
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .map(|test| test.file.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    assert!(!related.is_empty(), "the source test must be related");
    assert!(
        related
            .iter()
            .all(|file| file.ends_with("src/lib.rs") && !file.contains("target")),
        "{related:?}"
    );
    Ok(())
}

fn rate_test(call: &str) -> String {
    format!(
        "#[test]\nfn t() {{\n    assert_eq!({call}(5), 0);\n    assert_eq!({call}(9), 1);\n}}\n"
    )
}

/// A root member called `target` is a package, so its integration tests,
/// its flat `lib.rs` and its changes are read like any other member's. A
/// half reading (the change seeded, the test unseen) would be a false gap.
#[test]
fn a_root_member_named_target_reads_its_tests_and_flat_root() -> Result<(), String> {
    let workspace = "[workspace]\nmembers = [\"target\"]\nresolver = \"2\"\n";
    let flat = format!("{MANIFEST}[lib]\npath = \"lib.rs\"\n");
    let flat_source = format!("{RATE}{}", boundary_test("crate::rate"));
    let integration = rate_test("demo::rate");
    for (files, changed) in [
        (
            vec![
                ("Cargo.toml", workspace),
                ("target/Cargo.toml", MANIFEST),
                ("target/src/lib.rs", RATE),
                ("target/tests/it.rs", integration.as_str()),
            ],
            "target/src/lib.rs",
        ),
        (
            vec![
                ("Cargo.toml", workspace),
                ("target/Cargo.toml", flat.as_str()),
                ("target/lib.rs", flat_source.as_str()),
            ],
            "target/lib.rs",
        ),
    ] {
        assert_eq!(
            verdicts(&findings(&files, &boundary_diff(changed))?),
            exposed_in(changed)
        );
    }
    Ok(())
}

/// A `target` that no `Cargo.toml` sits beside and Cargo never marked is a
/// source directory, wherever the manifest puts the sources.
#[test]
fn a_target_directory_outside_the_usual_source_trees_is_analyzed() -> Result<(), String> {
    let test = boundary_test("crate::target::rate");
    let custom_lib = format!("{MANIFEST}[lib]\npath = \"my_src/lib.rs\"\n");
    let custom_root = format!("pub mod target;\n{test}");
    let flat = format!("{MANIFEST}[lib]\npath = \"lib.rs\"\n");
    let own = format!("{RATE}{}", boundary_test("crate::rate"));
    for (files, changed) in [
        (
            vec![
                ("Cargo.toml", custom_lib.as_str()),
                ("my_src/lib.rs", custom_root.as_str()),
                ("my_src/target/mod.rs", RATE),
            ],
            "my_src/target/mod.rs",
        ),
        (
            vec![
                ("Cargo.toml", "[workspace]\nmembers = [\"crates/target\"]\n"),
                ("crates/target/Cargo.toml", flat.as_str()),
                ("crates/target/lib.rs", own.as_str()),
            ],
            "crates/target/lib.rs",
        ),
        (
            vec![
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = [\"crates/target/foo\"]\n",
                ),
                ("crates/target/foo/Cargo.toml", MANIFEST),
                ("crates/target/foo/src/lib.rs", own.as_str()),
            ],
            "crates/target/foo/src/lib.rs",
        ),
    ] {
        assert_eq!(
            verdicts(&findings(&files, &boundary_diff(changed))?),
            exposed_in(changed)
        );
    }
    Ok(())
}

/// A packaged copy of a crate under a build directory is not source, even
/// where the path runs through `examples/`.
#[test]
fn a_committed_packaged_copy_seeds_nothing() -> Result<(), String> {
    let source = format!("{RATE}{}", boundary_test("crate::rate"));
    let copy = "examples/demo/target/package/demo-0.1.0/src/lib.rs";
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = [\"examples/demo\"]\n"),
        ("examples/demo/Cargo.toml", MANIFEST),
        ("examples/demo/src/lib.rs", source.as_str()),
        (copy, source.as_str()),
    ];
    assert_eq!(verdicts(&findings(&files, &boundary_diff(copy))?), vec![]);
    Ok(())
}

/// Cargo's output inside a member called `target` stays unread.
#[test]
fn the_build_output_of_a_member_named_target_stays_unread() -> Result<(), String> {
    let source = format!("{RATE}{}", boundary_test("crate::rate"));
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = [\"target\"]\n"),
        ("target/Cargo.toml", MANIFEST),
        ("target/src/lib.rs", source.as_str()),
        ("target/CACHEDIR.TAG", "x\n"),
        ("target/debug/build/g/out/copy.rs", source.as_str()),
    ];
    let diff = ["target/src/lib.rs", "target/debug/build/g/out/copy.rs"]
        .map(boundary_diff)
        .concat();
    assert_eq!(
        verdicts(&findings(&files, &diff)?),
        exposed_in("target/src/lib.rs")
    );
    Ok(())
}

/// The repo-wide seam listing of a committed checkout of `files`, with
/// `untracked` written afterwards.
fn repo_seams(files: &[(&str, &str)], untracked: &[(&str, &str)]) -> Result<String, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-ignored-below-target-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let write = |entries: &[(&str, &str)]| -> Result<(), String> {
        for (relative, text) in entries {
            let path = scratch.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, text).map_err(|error| error.to_string())?;
        }
        Ok(())
    };
    write(files)?;
    fixture_git_ok(&scratch.0, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&scratch.0, &["add", "-A"])?;
    fixture_git_ok(
        &scratch.0,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "base",
        ],
    )?;
    write(untracked)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--format", "repo-exposure-json", "--root"])
        .arg(&scratch.0)
        .current_dir(&scratch.0)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).replace('\\', "/"))
}

/// A gitignored tree below a source directory named `target` is pruned as it
/// is below any other name (#20757, #23446).
#[test]
fn a_gitignored_tree_below_a_directory_named_target_is_not_listed() -> Result<(), String> {
    let custom_lib = format!("{MANIFEST}[lib]\npath = \"lib/lib.rs\"\n");
    let generated = "pub fn gen_only(n: u32) -> u32 { if n > 3 { 1 } else { 0 } }\n";
    for (files, ignored, module) in [
        (
            vec![
                ("Cargo.toml", MANIFEST),
                (".gitignore", "src/target/scratch/\n"),
                ("src/lib.rs", "pub mod target;\n"),
                ("src/target/mod.rs", RATE),
            ],
            vec![("src/target/scratch/x.rs", generated)],
            "src/target/mod.rs",
        ),
        (
            vec![
                ("Cargo.toml", custom_lib.as_str()),
                (".gitignore", "lib/target/\n"),
                ("lib/lib.rs", RATE),
            ],
            vec![
                ("lib/target/debug/deps/x.d", "x\n"),
                ("lib/target/debug/build/f-1/out/g.rs", generated),
            ],
            "lib/lib.rs",
        ),
    ] {
        let listed = repo_seams(&files, &ignored)?;
        assert!(listed.contains(module), "{listed}");
        assert!(!listed.contains("gen_only"), "{listed}");
    }
    Ok(())
}

/// Without a manifest beside it, a `target` at the analysis root or beside
/// `src/` is still build output.
#[test]
fn a_target_directory_beside_a_source_tree_needs_no_manifest() -> Result<(), String> {
    let files = [("src/lib.rs", RATE), ("crates/a/src/lib.rs", RATE)];
    let output = [
        ("target/debug/build/g.rs", RATE),
        ("crates/a/target/debug/build/g.rs", RATE),
    ];
    let listed = repo_seams(&files, &output)?;
    assert!(listed.contains("src/lib.rs"), "{listed}");
    assert!(!listed.contains("target/debug"), "{listed}");
    Ok(())
}

/// Each marker Cargo writes names a manifest-less `target` as build output by
/// itself; the same directory without one is read.
#[test]
fn each_cargo_marker_alone_names_a_build_directory() -> Result<(), String> {
    let files = [("Cargo.toml", MANIFEST), ("src/lib.rs", RATE)];
    let generated = "pub fn gen_only(n: u32) -> u32 { if n > 3 { 1 } else { 0 } }\n";
    let copy = ("ci/target/package/x/src/lib.rs", generated);
    for marker in [
        "ci/target/CACHEDIR.TAG",
        "ci/target/.rustc_info.json",
        "ci/target/debug/.cargo-lock",
        "ci/target/release/.cargo-lock",
    ] {
        let listed = repo_seams(&files, &[copy, (marker, "")])?;
        assert!(listed.contains("src/lib.rs"), "{marker}: {listed}");
        assert!(!listed.contains("gen_only"), "{marker}: {listed}");
    }
    let unmarked = repo_seams(&files, &[copy])?;
    assert!(unmarked.contains("gen_only"), "{unmarked}");
    Ok(())
}

/// The analyzed-file list of a whole-workspace run names a walked file below
/// a directory named `target`; it is not withheld for the whole workspace
/// because a path has that component.
#[test]
fn the_analyzed_file_list_names_files_below_a_source_target() -> Result<(), String> {
    let custom_lib = format!("{MANIFEST}[lib]\npath = \"my_src/lib.rs\"\n");
    for (files, walked) in [
        (
            vec![
                ("Cargo.toml", custom_lib.as_str()),
                ("my_src/lib.rs", "pub mod target;\n"),
                ("my_src/target/mod.rs", RATE),
            ],
            "my_src/target/mod.rs",
        ),
        (
            vec![
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = [\"crates/target/foo\"]\n",
                ),
                ("crates/target/foo/Cargo.toml", MANIFEST),
                ("crates/target/foo/src/lib.rs", RATE),
            ],
            "crates/target/foo/src/lib.rs",
        ),
    ] {
        let listed = repo_seams(&files, &[])?;
        let report: serde_json::Value =
            serde_json::from_str(&listed).map_err(|error| error.to_string())?;
        let analyzed = &report["source_subject"]["corpus"]["analyzed_production_files"];
        let names = analyzed
            .as_array()
            .ok_or_else(|| format!("{walked}: no analyzed-file list in {listed}"))?;
        assert!(
            names.iter().any(|name| name.as_str() == Some(walked)),
            "{walked}: {analyzed}"
        );
    }
    Ok(())
}
