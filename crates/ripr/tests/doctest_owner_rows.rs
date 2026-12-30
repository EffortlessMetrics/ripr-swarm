//! A doc example's owner call is an input row (#19478, RIPR-SPEC-0279).
//!
//! rustdoc compiles each runnable example as its own crate that links the
//! library, so `halver::half(4)` there calls the owner through the
//! library's import name, the same call an integration test makes. That
//! call supplies the `n = 4` row the boundary reading names. `crate::half`,
//! a bare call with no import, another crate's name and a local `mod
//! halver` do not name the owner from the example's crate and supply none.
//! Two review findings on #19526 add controls: a constant the example
//! declares is not folded from the library file's same-named constant, and
//! a committed-history run reads the library's name from the committed
//! manifest, as the example's reach does, not from the checkout.

use ripr::{CheckInput, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const ROW: &str = "observed n values: 4";

/// `src/lib.rs` whose `half` has `example` as its doc example; the guard
/// is on line `example lines + 5`.
fn library(example: &[&str], guard: &str) -> String {
    let mut text = String::from("/// Halve an even number.\n///\n/// ```\n");
    for line in example {
        text.push_str(&format!("/// {line}\n"));
    }
    text.push_str("/// ```\n");
    text.push_str(&format!(
        "pub fn half(n: u32) -> u32 {{\n    if {guard} {{\n        return 0;\n    }}\n    n / 2\n}}\n"
    ));
    text
}

fn patch(example: &[&str], offset: usize) -> String {
    let guard_line = example.len() + 5 + offset;
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{start},3 +{start},3 @@
 pub fn half(n: u32) -> u32 {{
-    if n % 2 != 0 {{
+    if n > 9 {{
         return 0;
",
        start = guard_line - 1,
    )
}

/// The predicate finding on the guard line when `example` documents `half`
/// in a package whose manifest adds `lib_table`.
fn guard_finding(example: &[&str], lib_table: &str) -> Result<Finding, String> {
    guard_finding_with(example, lib_table, "")
}

/// [`guard_finding`] with `prefix` before the library's doc comment; the
/// guard moves down by the prefix's lines.
fn guard_finding_with(example: &[&str], lib_table: &str, prefix: &str) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-doctest-owner-rows-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir: {error}"))?;
    let files = [
        (
            "Cargo.toml",
            format!(
                "[package]\nname = \"halver\"\nversion = \"0.0.0\"\nedition = \"2021\"\n{lib_table}\n[workspace]\n"
            ),
        ),
        (
            "src/lib.rs",
            format!("{prefix}{}", library(example, "n > 9")),
        ),
        ("diff.patch", patch(example, prefix.lines().count())),
    ];
    for (path, text) in &files {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    });
    let _ = std::fs::remove_dir_all(&root);
    let findings = output?.findings;
    let line = example.len() + 5 + prefix.lines().count();
    let mut guards = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == line
    });
    match (guards.next(), guards.next()) {
        (Some(finding), None) => Ok(finding.clone()),
        other => Err(format!(
            "premise: exactly one predicate finding on the guard line, got {other:?} in {findings:?}"
        )),
    }
}

/// Whether the guard finding names the example's `n = 4` row. Only a
/// positive needs the example related; a negative may not relate at all.
fn reads_row(example: &[&str], lib_table: &str) -> Result<bool, String> {
    Ok(format!("{:?}", guard_finding(example, lib_table)?).contains(ROW))
}

fn assert_row(example: &[&str], lib_table: &str) -> Result<(), String> {
    let finding = guard_finding(example, lib_table)?;
    if finding.related_tests.is_empty() || !format!("{finding:?}").contains(ROW) {
        return Err(format!(
            "{example:?} should supply the n = 4 row: {finding:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_doc_example_call_through_the_crate_name_supplies_its_row() -> Result<(), String> {
    assert_row(&["assert_eq!(halver::half(4), 2);"], "")?;
    assert_row(&["use halver::half;", "assert_eq!(half(4), 2);"], "")
}

#[test]
fn a_renamed_library_is_named_by_its_lib_name_in_a_doc_example() -> Result<(), String> {
    let renamed = "\n[lib]\nname = \"hv\"\n";
    assert_row(&["assert_eq!(hv::half(4), 2);"], renamed)?;
    if reads_row(&["assert_eq!(halver::half(4), 2);"], renamed)? {
        return Err("the package name does not name a renamed library".to_string());
    }
    Ok(())
}

#[test]
fn a_doc_example_call_that_does_not_name_the_library_supplies_no_row() -> Result<(), String> {
    for example in [
        &["assert_eq!(crate::half(4), 2);"][..],
        &["assert_eq!(half(4), 2);"][..],
        &["assert_eq!(other::half(4), 2);"][..],
        &[
            "mod halver { pub fn half(n: u32) -> u32 { n } }",
            "assert_eq!(halver::half(4), 2);",
        ][..],
    ] {
        if reads_row(example, "")? {
            return Err(format!(
                "{example:?} does not call the owner from the example's crate"
            ));
        }
    }
    Ok(())
}

/// #20306: rustdoc runs the example of the item it documents and nothing
/// else, so another function's example in the same file is no related test of
/// `half`. One that calls `half` still is.
#[test]
fn another_functions_doc_example_relates_only_through_a_call() -> Result<(), String> {
    let own = &["assert_eq!(halver::half(4), 2);"];
    let same = |example: &str| {
        format!(
            "/// Are both equal?\n///\n/// ```\n/// {example}\n/// ```\npub fn same(a: u32, b: u32) -> bool {{\n    a == b\n}}\n\n"
        )
    };
    let names = |prefix: &str| -> Result<Vec<String>, String> {
        let finding = guard_finding_with(own, "", prefix)?;
        Ok(finding
            .related_tests
            .into_iter()
            .map(|test| test.name)
            .collect())
    };
    assert_eq!(
        names(&same("assert!(halver::same(1, 1));"))?,
        ["src/lib.rs - half (line 12)"]
    );
    let calling = names(&same("assert!(halver::same(halver::half(4), 2));"))?;
    assert!(
        calling
            .iter()
            .any(|name| name == "src/lib.rs - same (line 3)"),
        "{calling:?}"
    );
    // The call shapes below are not established as the owner's, but the
    // example runs it: it hands `half` over by name.
    let by_name = names(&same(
        "assert!([4].iter().copied().map(halver::half).eq([2]));",
    ))?;
    assert!(
        by_name
            .iter()
            .any(|name| name == "src/lib.rs - same (line 3)"),
        "{by_name:?}"
    );
    Ok(())
}

/// #20306: a private helper is usually tested through the example of the
/// public function that calls it, directly or through another helper. An
/// example whose function only shares the file stays out.
#[test]
fn a_doc_example_of_a_caller_in_the_file_is_a_related_test() -> Result<(), String> {
    let own = &["assert_eq!(halver::half(4), 2);"];
    let listed = |prefix: &str| -> Result<Vec<String>, String> {
        let finding = guard_finding_with(own, "", prefix)?;
        Ok(finding
            .related_tests
            .into_iter()
            .map(|test| test.name)
            .filter(|name| !name.contains(" - half ("))
            .collect())
    };
    let documented = |name: &str, call: &str, body: &str| {
        format!(
            "/// ```\n/// assert_eq!({call}, 3);\n/// ```\npub fn {name}(x: u32) -> u32 {{\n    {body}\n}}\n\n"
        )
    };
    let direct = documented("outer", "halver::outer(4)", "half(x) + 1");
    assert_eq!(listed(&direct)?, ["src/lib.rs - outer (line 1)"]);

    let through_helper = format!(
        "{}fn step(x: u32) -> u32 {{\n    half(x) + 1\n}}\n\n",
        documented("outer", "halver::outer(4)", "step(x)")
    );
    assert_eq!(listed(&through_helper)?, ["src/lib.rs - outer (line 1)"]);

    // `x.half()` is a method of another type, and a comment runs nothing.
    let unrelated = documented("other", "halver::other(3)", "// not half(x)\n    x");
    assert_eq!(listed(&unrelated)?, Vec::<String>::new());

    // A method example that reaches the owner through a private method.
    let methods = "pub struct Cart(pub u32);\nimpl Cart {\n    /// ```\n    /// assert_eq!(halver::Cart(4).total(), 2);\n    /// ```\n    pub fn total(&self) -> u32 {\n        self.part()\n    }\n    fn part(&self) -> u32 {\n        half(self.0)\n    }\n}\n\n";
    assert_eq!(listed(methods)?, ["src/lib.rs - total (line 3)"]);
    Ok(())
}

#[test]
fn a_doc_example_constant_is_not_folded_from_the_library_file() -> Result<(), String> {
    // The library file's `LIMIT` is 6 and the example's is 4, so folding the
    // library's would claim `n = 7`. The example's own declaration is not
    // folded either, so the argument stays unresolved.
    let example = [
        "const LIMIT: u32 = 4;",
        "assert_eq!(halver::half(LIMIT + 1), 0);",
    ];
    let finding = guard_finding_with(&example, "", "const LIMIT: u32 = 6;\n\n")?;
    let text = format!("{finding:?}");
    if text.contains("n = 7") || text.contains("observed n values: 7") {
        return Err(format!(
            "the library's LIMIT was folded into the example's call: {text}"
        ));
    }
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.email=ripr@example.invalid",
            "-c",
            "user.name=ripr",
        ])
        .args(args)
        .status()
        .map_err(|error| format!("git {args:?}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("git {args:?} exited with {status}"))
    }
}

#[test]
fn a_committed_run_names_the_library_from_the_committed_manifest() -> Result<(), String> {
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-doctest-owner-rows-committed-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir: {error}"))?;
    let example = ["assert_eq!(hv::half(4), 2);"];
    let manifest = |lib: &str| {
        format!(
            "[package]\nname = \"halver\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\nname = \"{lib}\"\n\n[workspace]\n"
        )
    };
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write("Cargo.toml", &manifest("hv"))?;
    write("src/lib.rs", &library(&example, "n % 2 != 0"))?;
    git(&root, &["init", "-q"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-qm", "base"])?;
    write("src/lib.rs", &library(&example, "n > 9"))?;
    git(&root, &["commit", "-qam", "edit"])?;
    // Only the checkout renames the library.
    write("Cargo.toml", &manifest("hv_next"))?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: Some("HEAD~1".to_string()),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    });
    let _ = std::fs::remove_dir_all(&root);
    let findings = output?.findings;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or_else(|| format!("premise: a predicate finding: {findings:?}"))?;
    if finding.related_tests.is_empty() || !format!("{finding:?}").contains(ROW) {
        return Err(format!(
            "the committed `hv::half(4)` row is missing: {finding:?}"
        ));
    }
    Ok(())
}
