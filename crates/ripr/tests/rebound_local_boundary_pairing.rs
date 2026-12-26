//! #20227: a local bound again by a form the pairing scan's `let name = ..`
//! reader does not see (a pattern `let`, a `for` pattern, a closure
//! parameter) hides the boundary binding of the same name for as
//! long as it is in scope, and a write in a later line of a wrapped
//! assertion is read.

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
            "ripr-rebound-local-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"rebound-local\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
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
fn an_assertion_on_a_rebound_local_does_not_pair_with_the_boundary_call() -> Result<(), String> {
    // Each test passes on the old source and on the changed one.
    let cases: &[&[&str]] = &[
        &[
            "let got = over(10);",
            "let _ = got;",
            "let (got, _n) = (true, 1);",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "let [got, _n] = [true, false];",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "for got in [true] {",
            "    assert_eq!(got, true);",
            "}",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "for got in [true] { assert_eq!(got, true); }",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "struct P {",
            "    got: bool,",
            "}",
            "let P { got } = P { got: true };",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "[true].iter().for_each(|got| assert_eq!(*got, true));",
        ],
        // A brace in the loop's header is not the loop's body.
        &[
            "let got = over(10);",
            "let _ = got;",
            "for got in [{ true }] {",
            "    assert_eq!(got, true);",
            "}",
        ],
        // A turbofish comma does not end the closure's body.
        &[
            "let got = over(10);",
            "let _ = got;",
            "let f = |got: bool| match std::cmp::max::<u8>(1, 2) { _ => {",
            "    assert_eq!(got, true);",
            "} };",
            "f(true);",
        ],
        // An attribute before the pattern `let` on its line.
        &[
            "let got = over(10);",
            "let _ = got;",
            "#[allow(unused)] let (got, _n) = (true, 1);",
            "assert_eq!(got, true);",
        ],
        // The pattern `let` still hides inside a later block, and after an
        // inner plain `let` of the name has ended.
        &[
            "let got = over(10);",
            "let _ = got;",
            "let (got, _n) = (true, 1);",
            "{",
            "    let got = over(10);",
            "    let _ = got;",
            "}",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "let f = |got: bool| assert_eq!(got, true);",
            "f(true);",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "let f = |got: bool| {",
            "    assert_eq!(got, true);",
            "};",
            "f(true);",
        ],
        // A write in a later line of the assertion's own operand.
        &[
            "let mut got = over(10);",
            "assert_eq!(",
            "    {",
            "        got = true;",
            "        got",
            "    },",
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
fn a_rebinding_that_has_ended_does_not_cost_the_boundary_binding_its_pairing() -> Result<(), String>
{
    // Each test fails on the old source and passes on the changed one.
    let cases: &[&[&str]] = &[
        &["let got = over(10);", "assert_eq!(got, true);"],
        &[
            "let got = over(10);",
            "for got in [false] {",
            "    let _ = got;",
            "}",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "for got in [false] { let _ = got; }",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "if let Some(got) = Some(false) {",
            "    let _ = got;",
            "}",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let f = |got: bool| !got;",
            "let _ = f(true);",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let f = |got: bool| {",
            "    !got",
            "};",
            "let _ = f(true);",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let _ = [1].iter().map(|got| got + 1).count();",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "{",
            "    let (got, _n) = (false, 1);",
            "    let _ = got;",
            "}",
            "assert_eq!(got, true);",
        ],
        // A plain `let` of the name after a pattern `let` is the binding in
        // force again.
        &[
            "let (got, _n) = (false, 1);",
            "let _ = got;",
            "let got = over(10);",
            "assert_eq!(got, true);",
        ],
        // The new binding is given the boundary result again.
        &[
            "let got = over(10);",
            "let (got, _n) = (over(10), 1);",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let (got, _n) = (got, 1);",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "let (_a, got) = ([0u8; 2], over(10));",
            "assert_eq!(got, true);",
        ],
        &[
            "let got = over(10);",
            "for got in [got] {",
            "    assert_eq!(got, true);",
            "}",
        ],
        &[
            "let got = over(10);",
            "let f = |got: bool| assert_eq!(got, true);",
            "f(over(10));",
        ],
        &[
            "let got = over(10);",
            "let _ = got;",
            "let (got, _n) = (true, 1);",
            "let _ = got;",
            "/* again */ let got = over(10);",
            "assert_eq!(got, true);",
        ],
        // A wrapped assertion that binds its own local below.
        &[
            "let mut got = over(10);",
            "assert_eq!(",
            "    got,",
            "    { let mut got = false; got = true; got }",
            ");",
        ],
        // A field name in a pattern binds nothing.
        &[
            "struct P {",
            "    got: bool,",
            "}",
            "let got = over(10);",
            "let P { got: _other } = P { got: false };",
            "assert_eq!(got, true);",
        ],
        // A second plain `let` on a line is not a pattern `let`.
        &[
            "let got = over(10);",
            "let _a = got; let got = over(10);",
            "assert_eq!(got, true);",
        ],
        // A write after a wrapped assertion's closing line runs after it.
        &[
            "let mut got = over(10);",
            "assert_eq!(",
            "    got,",
            "    true",
            "); got = false;",
            "let _ = got;",
        ],
        // An inner plain `let` of the name is the binding in force in its
        // block.
        &[
            "let (got, _n) = (false, 1);",
            "let _ = got;",
            "{",
            "    let got = over(10);",
            "    assert_eq!(got, true);",
            "}",
        ],
        // A wrapped assertion that writes nothing.
        &[
            "let got = over(10);",
            "assert_eq!(",
            "    got,",
            "    true",
            ");",
        ],
    ];
    for body in cases {
        assert_eq!(class_of(body)?, ExposureClass::Exposed, "{body:?}");
    }
    Ok(())
}
