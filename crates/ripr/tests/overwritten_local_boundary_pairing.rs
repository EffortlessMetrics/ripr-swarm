//! #20121: a test that overwrites the local holding the owner's result before
//! asserting on it observes the written value, not the boundary call. The
//! pairing scan voided plain assignments and `&mut` borrows only, so a tuple
//! assignment or `clone_from` left the boundary check reading `exposed`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-overwritten-local-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"overwritten-local\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(repo)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over(qty: u32) -> bool {
-    qty > 10
+    qty >= 10
 }
";

const BOOL_OWNER: &str = "pub fn over(qty: u32) -> bool {\n    qty >= 10\n}\n";

/// The class of the changed boundary check under a test with the given body
/// lines.
fn class_of(body: &[&str]) -> Result<ExposureClass, String> {
    class_under(BOOL_OWNER, PATCH, body)
}

const VEC_OWNER: &str =
    "pub fn pick(qty: u32) -> Vec<u32> {\n    if qty >= 10 { vec![2, 1] } else { vec![9] }\n}\n";

const VEC_PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn pick(qty: u32) -> Vec<u32> {
-    if qty > 10 { vec![2, 1] } else { vec![9] }
+    if qty >= 10 { vec![2, 1] } else { vec![9] }
 }
";

fn class_under(owner: &str, patch: &str, body: &[&str]) -> Result<ExposureClass, String> {
    let body: String = body
        .iter()
        .map(|line| format!("        {line}\n"))
        .collect();
    let lib = format!(
        "{owner}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n{body}    }}\n}}\n"
    );
    let repo = TempRepo::create(&lib, patch)?;
    let report = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let changed: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == 2
        })
        .collect();
    match changed.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!("{body}: {} predicate findings", other.len())),
    }
}

#[test]
fn a_local_overwritten_before_the_assertion_does_not_pair() -> Result<(), String> {
    // Each test passes on the old source and on the changed one.
    let cases: &[&[&str]] = &[
        &[
            "let mut got = over(10);",
            "got.clone_from(&true);",
            "assert_eq!(got, true);",
        ],
        &[
            "let mut got = over(10);",
            "(got, _) = (true, 0);",
            "assert_eq!(got, true);",
        ],
        &[
            "let mut got = over(10);",
            "[got, _] = [true, false];",
            "assert_eq!(got, true);",
        ],
        &[
            "let mut got = over(10);",
            "got = true;",
            "assert_eq!(got, true);",
        ],
        // An inner local that never held the owner's result keeps hiding the
        // outer boundary binding when one of the new forms overwrites it.
        &[
            "let got = over(10);",
            "let _ = got;",
            "{",
            "    let mut got = false;",
            "    (got, _) = (true, 0);",
            "    assert_eq!(got, true);",
            "}",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "{",
            "    let mut got = false;",
            "    got.clone_from(&true);",
            "    assert_eq!(got, true);",
            "}",
        ],
        // A new-form write followed by a plain one lands on the same
        // binding: the plain write must not fall through to the middle local
        // and uncover the outer boundary binding.
        &[
            "let got = over(10);",
            "let _ = got;",
            "{",
            "    let got = true;",
            "    {",
            "        let mut got = over(10);",
            "        (got, _) = (false, 0);",
            "        got = false;",
            "        let _ = got;",
            "    }",
            "    assert_eq!(got, true);",
            "}",
        ],
    ];
    for body in cases {
        assert_eq!(class_of(body)?, ExposureClass::WeaklyExposed, "{body:?}");
    }
    Ok(())
}

#[test]
fn a_local_that_still_holds_the_owner_result_keeps_its_pairing() -> Result<(), String> {
    // Each test fails on the old source and passes on the changed one.
    let cases: &[&[&str]] = &[
        &["let got = over(10);", "assert_eq!(got, true);"],
        &[
            "let mut got = over(10);",
            "assert_eq!(got, true);",
            "got = false;",
            "let _ = got;",
        ],
        &[
            "let mut got = over(10);",
            "assert_eq!(got, true);",
            "got.clone_from(&false);",
            "let _ = got;",
        ],
        &[
            "let mut got = over(10);",
            "assert_eq!(got, true);",
            "(got, _) = (false, 0);",
            "let _ = got;",
        ],
        &[
            "let mut got = over(10);",
            "let mut other = false;",
            "other.clone_from(&got);",
            "let _ = other;",
            "assert_eq!(got, true);",
        ],
        // A method call that keeps the value, and a name that is only read
        // on the left of an assignment, are not writes.
        &[
            "let mut got = over(10);",
            "got.to_string();",
            "assert_eq!(got, true);",
        ],
        &[
            "let mut got = over(10);",
            "got.clone_from(&got.clone());",
            "assert_eq!(got, true);",
        ],
        &[
            "let mut seen = [false, false];",
            "let got = over(10);",
            "seen[got as usize] = true;",
            "let _ = seen;",
            "assert_eq!(got, true);",
        ],
        &[
            "let mut seen = [0, 0];",
            "let got = over(10);",
            "let n;",
            "(seen[got as usize], n) = (1, 2);",
            "let _ = (seen, n);",
            "assert_eq!(got, true);",
        ],
    ];
    for body in cases {
        assert_eq!(class_of(body)?, ExposureClass::Exposed, "{body:?}");
    }
    Ok(())
}

/// Each test fails on the old source and passes on the changed one: a method
/// call that reads the local, or changes it from the owner's value, is not an
/// overwrite, and neither is a write after the assertion on its own line.
#[test]
fn a_method_call_on_the_owner_result_is_not_an_overwrite() -> Result<(), String> {
    let cases: &[(&str, &str)] = &[
        ("let _ = got.len();", "assert_eq!(got, vec![2, 1]);"),
        ("let _ = got.is_empty();", "assert_eq!(got, vec![2, 1]);"),
        ("got.sort();", "assert_eq!(got, vec![1, 2]);"),
        ("got.push(7);", "assert_eq!(got, vec![2, 1, 7]);"),
        ("got.truncate(1);", "assert_eq!(got, vec![2]);"),
        (
            "got.iter().for_each(|item| println!(\"{item}\"));",
            "assert_eq!(got, vec![2, 1]);",
        ),
        ("", "assert_eq!(got, vec![2, 1]); got.clone_from(&vec![]);"),
        ("", "assert_eq!(got, vec![2, 1]); (got, _) = (vec![], 0);"),
    ];
    for (between, assertion) in cases {
        let body = ["let mut got = pick(10);", between, assertion];
        assert_eq!(
            class_under(VEC_OWNER, VEC_PATCH, &body)?,
            ExposureClass::Exposed,
            "{body:?}"
        );
    }
    // The same owner overwritten: before the assertion on its own line, and
    // between two assertions that share a line.
    for assertion in [
        "got.clone_from(&vec![1]); assert_eq!(got, vec![1]);",
        "got.clone_from(&vec![1]); assert_eq!(got, vec![1]); got.clone_from(&vec![]);",
        "assert!(got.len() < 9); got.clone_from(&vec![1]); assert_eq!(got, vec![1]);",
    ] {
        let body = ["let mut got = pick(10);", assertion];
        assert_eq!(
            class_under(VEC_OWNER, VEC_PATCH, &body)?,
            ExposureClass::WeaklyExposed,
            "{body:?}"
        );
    }
    Ok(())
}
