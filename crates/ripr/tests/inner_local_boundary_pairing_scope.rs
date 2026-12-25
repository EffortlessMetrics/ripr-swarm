//! #20144: the pairing scan tracks same-named locals per block. A written
//! inner local was dropped from scope, which uncovered the outer boundary
//! binding, and a block was only closed when its line's braces netted below
//! the line's start, so `} else {` kept the inner local alive.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-inner-local-scope-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"inner-local-scope\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), PATCH).map_err(|e| e.to_string())?;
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

/// The class of the changed boundary check under a test with the given body
/// lines.
fn class_of(body: &[&str]) -> Result<ExposureClass, String> {
    let body: String = body
        .iter()
        .map(|line| format!("        {line}\n"))
        .collect();
    let lib = format!(
        "pub fn over(qty: u32) -> bool {{\n    qty >= 10\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n{body}    }}\n}}\n"
    );
    let repo = TempRepo::create(&lib)?;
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
fn an_assertion_on_an_inner_local_does_not_pair_with_the_outer_call() -> Result<(), String> {
    // Each test passes on the old source and on the changed one.
    let cases: &[&[&str]] = &[
        // A written inner local stays in scope and keeps hiding the outer.
        &[
            "let got = over(10);",
            "let _ = got;",
            "{",
            "    let mut got = false;",
            "    got = true;",
            "    assert_eq!(got, true);",
            "}",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "{",
            "    let mut got = false;",
            "    got |= true;",
            "    assert_eq!(got, true);",
            "}",
        ],
        // The closing brace on the assertion's line does not end the block
        // before the assertion.
        &[
            "let got = over(10);",
            "let _ = got;",
            "{",
            "    let got = true;",
            "    assert_eq!(got, true); }",
        ],
        // The inner local ends at its brace, so the write in the `else`
        // block lands on the outer binding.
        &[
            "let mut got = over(10);",
            "if false {",
            "    let got = false;",
            "    let _ = got;",
            "} else {",
            "    got = true;",
            "}",
            "assert_eq!(got, true);",
        ],
        &[
            "let mut got = over(10);",
            "{",
            "    let got = false;",
            "    let _ = got;",
            "} got = true;",
            "assert_eq!(got, true);",
        ],
        // Code before the assertion on its own line: the inner block is
        // closed there, so the assertion reads the outer local.
        &[
            "let got = over(50);",
            "{",
            "    let got = over(10);",
            "    let _ = got; } assert_eq!(got, true);",
        ],
        // A write inside the assertion's own operand is still read.
        &[
            "let mut got = over(10);",
            "assert_eq!({ got = true; got }, true);",
        ],
        // The assertion's text in a comment earlier on the line does not
        // hide the write before the real assertion.
        &[
            "let mut got = over(10);",
            "/* was: assert_eq!(got, true); */ got = true; assert_eq!(got, true);",
        ],
        // A multi-line assertion after a closed block on the same line.
        &[
            "let got = over(50);",
            "{",
            "    let got = over(10);",
            "    debug_assert_eq!(1, 1); let _ = got; } assert_eq!(",
            "    got,",
            "    true",
            ");",
        ],
    ];
    for body in cases {
        assert_eq!(class_of(body)?, ExposureClass::WeaklyExposed, "{body:?}");
    }
    Ok(())
}

#[test]
fn an_inner_local_does_not_cost_the_outer_binding_its_pairing() -> Result<(), String> {
    // Each test fails on the old source and passes on the changed one.
    let cases: &[&[&str]] = &[
        &[
            "let got = over(10);",
            "{",
            "    let mut got = false;",
            "    got = true;",
            "    let _ = got;",
            "}",
            "assert_eq!(got, true);",
        ],
        // The inner local, written or not, ends at its brace even when the
        // next block opens on the same line.
        &[
            "let got = over(10);",
            "{",
            "    let got = false;",
            "    let _ = got;",
            "} {",
            "    assert_eq!(got, true);",
            "}",
        ],
        &[
            "let got = over(10);",
            "{",
            "    let mut got = false;",
            "    got = true;",
            "    let _ = got;",
            "} {",
            "    assert_eq!(got, true);",
            "}",
        ],
        // A write to an inner boundary local does not void the outer one.
        &[
            "let got = over(10);",
            "{",
            "    let mut got = over(10);",
            "    got = false;",
            "    got.clone_from(&false);",
            "    let _ = got;",
            "}",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "{",
            "    let got = over(50);",
            "    let _ = got; } assert_eq!(got, true);",
        ],
        // A block's last write without a semicolon lands on the inner local.
        &[
            "let got = over(10);",
            "if true {",
            "    let mut got = over(10);",
            "    let _ = &got;",
            "    got = false",
            "};",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "{",
            "    let got = over(50);",
            "    assert_eq!(1, 1); let _ = got; } assert_eq!(",
            "    got,",
            "    true",
            ");",
        ],
        // A write after the assertion on its line runs after it.
        &[
            "let mut got = over(10);",
            "assert_eq!(got, true); got = false;",
            "let _ = got;",
        ],
    ];
    for body in cases {
        assert_eq!(class_of(body)?, ExposureClass::Exposed, "{body:?}");
    }
    Ok(())
}
